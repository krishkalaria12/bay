//! The address's popovers and their parts (components/toolbar/buttons.tsx Popover, PopoverRow, PopoverSeparator,
//! Toggle, PromptButton), as Site Controls and the zoom bubble draw them.

use crate::controls::ToggleFace;
use crate::{Icon, centered, color, h_gap, icon_box, txt};
use bay_theme::Theme;
use gpui::{
    AnyElement, Div, ElementId, FontWeight, Rgba, Role, SharedString, Stateful, div, prelude::*, px,
};

/// The popovers' fill: what React's tint over a menu's material comes to.
pub fn fill(theme: &Theme) -> &'static str {
    if theme.dark { "#262425" } else { "#FCFBFC" }
}

/// The popover's card: its fill, a hairline and a shadow.
pub fn surface(theme: &Theme, width: f32) -> gpui::VisualEffect {
    surface_with_arrow(theme, width, None)
}

/// The card as React's Popover stacks it: a near-opaque fill, the menu material, a tint, then the arrow over them
/// (the arrow's lower half matches the fill, so only the part above the card shows).
pub fn surface_with_arrow(theme: &Theme, width: f32, arrow_at: Option<f32>) -> gpui::VisualEffect {
    gpui::visual_effect(gpui::VisualEffectMaterial::Menu)
        .blending(gpui::VisualEffectBlending::WithinWindow)
        .state(gpui::VisualEffectState::Active)
        .w(px(width))
        .relative()
        // AppKit lays a 13 pt line of the system font out 16 pt high.
        .line_height(gpui::relative(16. / 13.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border(px(0.5))
        .border_color(color(if theme.dark {
            "rgba(255,255,255,0.14)"
        } else {
            "rgba(0,0,0,0.12)"
        }))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.45 } else { 0.16 }),
            offset: gpui::point(px(0.), px(8.)),
            blur_radius: px(18.),
            spread_radius: px(0.),
            inset: false,
        }])
        .when(cfg!(target_os = "macos"), |d| {
            d.child(layer(if theme.dark {
                "rgba(38,36,37,0.94)"
            } else {
                "rgba(252,251,252,0.96)"
            }))
            .child(layer(if theme.dark {
                "rgba(38,36,37,0.72)"
            } else {
                "rgba(252,251,252,0.7)"
            }))
        })
        .when(!cfg!(target_os = "macos"), |d| d.child(layer(fill(theme))))
        .children(arrow_at.map(|at| arrow(theme, at)))
        .occlude()
}

/// One of the card's fills, over its whole rounded frame.
fn layer(fill: &str) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(12.))
        .bg(color(fill))
        .pointer_events_none()
}

/// A row's hover and press fill.
pub fn row_fill(theme: &Theme, pressed: bool) -> Rgba {
    color(match (theme.dark, pressed) {
        (true, true) => "rgba(255,255,255,0.12)",
        (true, false) => "rgba(255,255,255,0.07)",
        (false, true) => "rgba(0,0,0,0.1)",
        (false, false) => "rgba(0,0,0,0.06)",
    })
}

/// A popover row (PopoverRow): its symbol, title, detail and accessory; it lights under the pointer when it acts.
pub struct Row<'a> {
    id: ElementId,
    title: &'a str,
    icon: Option<&'a str>,
    tint: Option<Rgba>,
    detail: Option<&'a str>,
    accessory: Option<AnyElement>,
    acts: bool,
}

pub fn row(id: impl Into<ElementId>, title: &str) -> Row<'_> {
    Row {
        id: id.into(),
        title,
        icon: None,
        tint: None,
        detail: None,
        accessory: None,
        acts: false,
    }
}

impl<'a> Row<'a> {
    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn tint(mut self, tint: Option<Rgba>) -> Self {
        self.tint = tint;
        self
    }

    pub fn detail(mut self, detail: Option<&'a str>) -> Self {
        self.detail = detail;
        self
    }

    pub fn accessory(mut self, accessory: Option<AnyElement>) -> Self {
        self.accessory = accessory;
        self
    }

    pub fn acts(mut self, acts: bool) -> Self {
        self.acts = acts;
        self
    }

    pub fn build(self, theme: &Theme) -> Stateful<Div> {
        let (fill, press) = (row_fill(theme, false), row_fill(theme, true));
        let tint = self.tint.unwrap_or_else(|| color(&theme.icon));
        h_gap(9.)
            .id(self.id)
            .flex_none()
            .min_h(px(32.))
            .mx(px(5.))
            .px(px(8.))
            .rounded(px(7.))
            .when(self.acts, |d| {
                d.role(Role::Button)
                    .hover(move |s| s.bg(fill))
                    .active(move |s| s.bg(press))
            })
            .aria_label(SharedString::from(self.title.to_owned()))
            .when_some(self.icon, |d, icon| d.child(icon_box(icon, 13., 18., tint)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(6.))
                    .child(
                        txt(self.title.to_owned(), 13., color(&theme.text_primary))
                            .line_height(px(16.))
                            .truncate(),
                    )
                    .when_some(self.detail, |d, detail| {
                        d.child(
                            txt(detail.to_owned(), 11., color(&theme.text_secondary))
                                .mt(px(1.))
                                .line_height(px(13.))
                                .line_clamp(2),
                        )
                    }),
            )
            .children(self.accessory)
    }
}

/// The hairline between groups (PopoverSeparator).
pub fn separator(theme: &Theme) -> Div {
    div()
        .h(px(0.5))
        .my(px(5.))
        .mx(px(13.))
        .flex_none()
        .bg(color(if theme.dark {
            "rgba(255,255,255,0.12)"
        } else {
            "rgba(0,0,0,0.1)"
        }))
}

/// A section's heading ("This site", "Boosts").
pub fn heading(theme: &Theme, title: &str, top: f32) -> Div {
    txt(title.to_owned(), 13., color(&theme.text_primary))
        .px(px(14.))
        .pt(px(top))
        .pb(px(5.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
}

/// The popover's switch (Toggle): blue when on.
pub fn toggle(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let id: ElementId = id.into();
    div()
        .id(id.clone())
        .flex_none()
        .w(px(30.))
        .h(px(17.))
        .rounded(px(9.))
        .role(Role::Switch)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::controls::focus_ring(theme.dark))
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .child(ToggleFace {
            key: SharedString::from(format!("{id}-face")),
            on,
            off_color: color(if theme.dark {
                "rgba(255,255,255,0.16)"
            } else {
                "rgba(0,0,0,0.12)"
            }),
            on_color: color("#3478F6"),
            knob: 14.,
            travel: 13.,
            knob_border: false,
        })
}

/// A permission's value with its pop-up chevrons (ValueButton).
pub fn value_button(id: impl Into<ElementId>, theme: &Theme, title: &str) -> Stateful<Div> {
    let ink = color(&theme.text_secondary);
    h_gap(3.)
        .id(id.into())
        .flex_none()
        .h(px(22.))
        .pl(px(8.))
        .pr(px(5.))
        .rounded(px(6.))
        .role(Role::Button)
        .hover(|s| s.bg(color(&theme.toolbar_hover)))
        .text_size(px(12.))
        .line_height(px(15.))
        .text_color(ink)
        .child(SharedString::from(title.to_owned()))
        .child(Icon::new("chevron.up.chevron.down").size(9.).color(ink))
}

/// A plain button with words (PromptButton).
pub fn prompt_button(id: impl Into<ElementId>, theme: &Theme, title: &str) -> Stateful<Div> {
    let (rest, hover, press) = if theme.dark {
        (
            "rgba(255,255,255,0.1)",
            "rgba(255,255,255,0.14)",
            "rgba(255,255,255,0.18)",
        )
    } else {
        ("rgba(0,0,0,0.06)", "rgba(0,0,0,0.09)", "rgba(0,0,0,0.12)")
    };
    centered()
        .id(id.into())
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .rounded(px(8.))
        .role(Role::Button)
        .bg(color(rest))
        .hover(move |s| s.bg(color(hover)))
        .active(move |s| s.bg(color(press)))
        .text_size(px(13.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(title.to_owned()))
}

/// A tile of the panel's top row (ActionTile): a symbol (or what's given) on a rounded fill.
pub fn tile(
    id: impl Into<ElementId>,
    theme: &Theme,
    title: &str,
    width: Option<f32>,
    disabled: bool,
) -> Stateful<Div> {
    let rest = if theme.dark {
        "rgba(255,255,255,0.06)"
    } else {
        "rgba(0,0,0,0.05)"
    };
    let (hover, press) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    centered()
        .id(id.into())
        .h(px(40.))
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.flex_1().min_w_0(),
        })
        .rounded(px(12.))
        .relative()
        .bg(color(rest))
        .role(Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.hover(move |s| s.bg(hover)).active(move |s| s.bg(press))
        })
        .tooltip(crate::tooltip(title.to_owned()))
}

/// A tile's symbol.
pub fn tile_icon(theme: &Theme, icon: &str) -> Icon {
    Icon::new(icon).size(18.).color(color(&theme.text_primary))
}

/// A small square stepper button (StepButton).
pub fn step_button(id: impl Into<ElementId>, theme: &Theme, icon: &str) -> Stateful<Div> {
    let rest = if theme.dark {
        "rgba(255,255,255,0.06)"
    } else {
        "rgba(0,0,0,0.05)"
    };
    let (hover, press) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    centered()
        .id(id.into())
        .flex_none()
        .w(px(24.))
        .h(px(22.))
        .rounded(px(6.))
        .role(Role::Button)
        .bg(color(rest))
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(press))
        .child(
            Icon::new(icon)
                .size(10.)
                .weight(600)
                .color(color(&theme.icon)),
        )
}

/// The arrow over a panel opened from the sidebar's field, pointing at its button: React's 12 pt square turned 45°
/// in the panel's fill, with a hairline on its two upper sides only (GPUI draws every side of a turned box's
/// border), painted over the card's own hairline as React's sits above the Surface's border.
pub fn arrow(theme: &Theme, left: f32) -> Div {
    let fill = color(fill(theme));
    let line = color(if theme.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.12)"
    });
    // Half the square's diagonal, and how far the inset 0.5 pt border's centre line sits below each upper side.
    let half = 6. * std::f32::consts::SQRT_2;
    let inset = 0.25 * std::f32::consts::SQRT_2;
    div()
        .absolute()
        .top(px(-9.))
        .left(px(left - 3.))
        .size(px(18.))
        .pointer_events_none()
        .child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let at = |x: f32, y: f32| bounds.origin + gpui::point(px(9. + x), px(9. + y));
                    let mut body = gpui::PathBuilder::fill();
                    body.move_to(at(-half, 0.));
                    body.line_to(at(0., -half));
                    body.line_to(at(half, 0.));
                    body.line_to(at(0., half));
                    body.close();
                    if let Ok(path) = body.build() {
                        window.paint_path(path, fill);
                    }
                    let mut edge = gpui::PathBuilder::stroke(px(0.5));
                    edge.move_to(at(-half, inset));
                    edge.line_to(at(0., -half + inset));
                    edge.line_to(at(half, inset));
                    if let Ok(path) = edge.build() {
                        window.paint_path(path, line);
                    }
                },
            )
            .size_full(),
        )
}

/// The scaled AppKit-style spokes used by CastPicker and DeviceChooser's ActivityIndicator.
pub fn activity_indicator(theme: &Theme, frame: f32) -> gpui::AnimationElement<Div> {
    use gpui::AnimationExt;
    let ink = color(&theme.text_secondary);
    div().size(px(frame)).flex_none().with_animation(
        "activity-indicator",
        gpui::Animation::new(std::time::Duration::from_millis(1000)).repeat(),
        move |d, t| {
            let lead = (t * 8.).floor() as i32 % 8;
            d.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        // Keep the unscaled layout frame while drawing the indicator at 0.6.
                        let (inner, outer, width) = (3.5 * 0.6, 7.5 * 0.6, 1.75 * 0.6);
                        let centre = bounds.center();
                        for i in 0..8 {
                            let angle = i as f32 / 8. * std::f32::consts::TAU;
                            let (sin, cos) = angle.sin_cos();
                            let at = |r: f32| centre + gpui::point(px(r * sin), px(-r * cos));
                            let mut spoke = gpui::PathBuilder::stroke(px(width)).with_style(
                                gpui::PathStyle::Stroke(gpui::StrokeOptions {
                                    line_width: width,
                                    line_cap: gpui::LineCap::Round,
                                    ..Default::default()
                                }),
                            );
                            spoke.move_to(at(inner));
                            spoke.line_to(at(outer));
                            let behind = (lead - i).rem_euclid(8) as f32;
                            let alpha = ink.a * (1. - behind * 0.1);
                            if let Ok(path) = spoke.build() {
                                window.paint_path(path, Rgba { a: alpha, ..ink });
                            }
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}
