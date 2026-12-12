//! The address's popovers and their parts (components/toolbar/buttons.tsx Popover, PopoverRow, PopoverSeparator,
//! Toggle, PromptButton), as Site Controls and the zoom bubble draw them.

use bay_theme::Theme;
use bay_widgets::{Icon, color};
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
pub fn row_fill(theme: &Theme, pressed: bool) -> gpui::Rgba {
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
        div()
            .id(self.id)
            .flex_none()
            .min_h(px(32.))
            .mx(px(5.))
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(9.))
            .when(self.acts, |d| {
                d.role(Role::Button)
                    .hover(move |s| s.bg(fill))
                    .active(move |s| s.bg(press))
            })
            .aria_label(SharedString::from(self.title.to_owned()))
            .when_some(self.icon, |d, icon| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).size(13.).color(tint)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(16.))
                            .text_color(color(&theme.text_primary))
                            .truncate()
                            .child(SharedString::from(self.title.to_owned())),
                    )
                    .when_some(self.detail, |d, detail| {
                        d.child(
                            div()
                                .mt(px(1.))
                                .text_size(px(11.))
                                .line_height(px(13.))
                                .text_color(color(&theme.text_secondary))
                                .line_clamp(2)
                                .child(SharedString::from(detail.to_owned())),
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
    div()
        .px(px(14.))
        .pt(px(top))
        .pb(px(5.))
        .text_size(px(13.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(title.to_owned()))
}

/// The popover's switch (Toggle): blue when on.
pub fn toggle(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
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
        .on_focus_visible_paint(bay_widgets::controls::focus_ring(theme.dark))
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .child(ToggleFace {
            key: SharedString::from(format!("{id}-face")),
            on,
            dark: theme.dark,
        })
}

#[derive(gpui::IntoElement)]
struct ToggleFace {
    key: SharedString,
    on: bool,
    dark: bool,
}

impl gpui::RenderOnce for ToggleFace {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl gpui::IntoElement {
        use bay_runtime::overlay_motion::{Curve, Presence};
        let reduced = cx.reduce_motion();
        let motion = window.use_keyed_state(self.key, cx, |_, _| Presence::at_rest(self.on));
        let now = crate::motion::now();
        let (progress, moving) = motion.update(cx, |motion, _| {
            if reduced {
                *motion = Presence::at_rest(self.on);
            } else {
                motion.set(self.on, 0.150, Curve::OutQuad, now);
            }
            (motion.value(now, reduced), motion.moving(now, reduced))
        });
        if moving {
            window.request_animation_frame();
        }
        let off = color(if self.dark {
            "rgba(255,255,255,0.16)"
        } else {
            "rgba(0,0,0,0.12)"
        });
        let on = color("#3478F6");
        let channel = |from: f32, to: f32| {
            ((from.powf(2.2) + (to.powf(2.2) - from.powf(2.2)) * progress)
                .max(0.)
                .powf(1. / 2.2)
                * 255.)
                .round()
                / 255.
        };
        let fill = gpui::Rgba {
            r: channel(off.r, on.r),
            g: channel(off.g, on.g),
            b: channel(off.b, on.b),
            a: off.a + (on.a - off.a) * progress,
        };
        div().size_full().p(px(1.5)).rounded(px(9.)).bg(fill).child(
            div()
                .ml(px(13. * progress))
                .size(px(14.))
                .rounded(px(7.))
                .bg(gpui::white()),
        )
    }
}

/// A permission's value with its pop-up chevrons (ValueButton).
pub fn value_button(id: impl Into<gpui::ElementId>, theme: &Theme, title: &str) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex_none()
        .h(px(22.))
        .pl(px(8.))
        .pr(px(5.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(3.))
        .role(Role::Button)
        .hover(|s| s.bg(color(&theme.toolbar_hover)))
        .text_size(px(12.))
        .line_height(px(15.))
        .text_color(color(&theme.text_secondary))
        .child(SharedString::from(title.to_owned()))
        .child(
            Icon::new("chevron.up.chevron.down")
                .size(9.)
                .color(color(&theme.text_secondary)),
        )
}

/// A plain button with words (PromptButton).
pub fn prompt_button(id: impl Into<gpui::ElementId>, theme: &Theme, title: &str) -> Stateful<Div> {
    let tint = |a: f32| {
        if theme.dark {
            format!("rgba(255,255,255,{a})")
        } else {
            format!("rgba(0,0,0,{a})")
        }
    };
    let (rest, hover, press) = if theme.dark {
        (tint(0.1), tint(0.14), tint(0.18))
    } else {
        (tint(0.06), tint(0.09), tint(0.12))
    };
    div()
        .id(id.into())
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .role(Role::Button)
        .bg(color(&rest))
        .hover(move |s| s.bg(color(&hover)))
        .active(move |s| s.bg(color(&press)))
        .text_size(px(13.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(&theme.text_primary))
        .child(SharedString::from(title.to_owned()))
}

/// A tile of the panel's top row (ActionTile): a symbol (or what's given) on a rounded fill.
pub fn tile(
    id: impl Into<gpui::ElementId>,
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
    let (hover, press) = (theme.toolbar_hover.clone(), theme.toolbar_pressed.clone());
    div()
        .id(id.into())
        .h(px(40.))
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.flex_1().min_w_0(),
        })
        .rounded(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .bg(color(rest))
        .role(Role::Button)
        .aria_label(SharedString::from(title.to_owned()))
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.hover(move |s| s.bg(color(&hover)))
                .active(move |s| s.bg(color(&press)))
        })
        .tooltip(bay_widgets::tooltip(title.to_owned()))
}

/// A tile's symbol.
pub fn tile_icon(theme: &Theme, icon: &str) -> Icon {
    Icon::new(icon).size(18.).color(color(&theme.text_primary))
}

/// A small square stepper button (StepButton).
pub fn step_button(id: impl Into<gpui::ElementId>, theme: &Theme, icon: &str) -> Stateful<Div> {
    let rest = if theme.dark {
        "rgba(255,255,255,0.06)"
    } else {
        "rgba(0,0,0,0.05)"
    };
    let (hover, press) = (theme.toolbar_hover.clone(), theme.toolbar_pressed.clone());
    div()
        .id(id.into())
        .flex_none()
        .w(px(24.))
        .h(px(22.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .role(Role::Button)
        .bg(color(rest))
        .hover(move |s| s.bg(color(&hover)))
        .active(move |s| s.bg(color(&press)))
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
