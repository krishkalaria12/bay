//! Onboarding's pieces (onboarding/ui.tsx, steps.tsx StepLayout): its colours, the step's progress and title, its
//! buttons, tiles, check rows and the layout of a step beside its preview.

use bay_runtime::onboarding::{STEPS, Step};
use bay_widgets::{Icon, color};
use gpui::{
    AnimationExt, AnyElement, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Rgba,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

/// onboardingColors, in dark and light.
#[derive(Clone, Copy)]
pub struct Colors {
    pub dark: bool,
    /// Over the blurred window behind the card (BackgroundOverlay).
    pub overlay: Rgba,
    pub card: Rgba,
    pub card_border: Rgba,
    pub title: Rgba,
    pub subtitle: Rgba,
    pub footnote: Rgba,
    pub steps: Rgba,
    pub row: Rgba,
    pub row_border: Rgba,
    pub row_subtitle: Rgba,
    pub primary: Rgba,
    pub primary_hover: Rgba,
    pub primary_text: Rgba,
    pub button: Rgba,
    pub button_hover: Rgba,
    pub button_text: Rgba,
    pub outlined_hover: Rgba,
    pub no_thanks_border: Rgba,
    pub no_thanks_text: Rgba,
    pub icon_container: Rgba,
    pub separator: Rgba,
    pub preview: Rgba,
    pub preview_border: Rgba,
    pub progress_track: Rgba,
    pub progress_fill: Rgba,
    pub checkbox: Rgba,
    pub checkbox_border: Rgba,
    pub checkbox_on: Rgba,
    pub checkmark: Rgba,
}

impl Colors {
    pub fn of(dark: bool) -> Self {
        let c = color;
        if dark {
            Self {
                dark,
                overlay: c("rgba(0,0,0,0.6)"),
                card: c("#161616"),
                card_border: c("rgba(254,255,255,0.3)"),
                title: c("#FEFFFF"),
                subtitle: c("rgba(254,255,255,0.6)"),
                footnote: c("rgba(255,255,255,0.5)"),
                steps: c("rgba(255,255,255,0.3)"),
                row: c("rgba(255,255,255,0.08)"),
                row_border: c("rgba(255,255,255,0.16)"),
                row_subtitle: c("rgba(255,255,255,0.6)"),
                primary: c("rgba(255,255,255,0.85)"),
                primary_hover: c("rgba(255,255,255,0.9)"),
                primary_text: c("#000000"),
                button: c("rgba(255,255,255,0.08)"),
                button_hover: c("rgba(255,255,255,0.1)"),
                button_text: c("#FFFFFF"),
                outlined_hover: c("rgba(255,255,255,0.03)"),
                no_thanks_border: c("rgba(254,255,255,0.2)"),
                no_thanks_text: c("rgba(254,255,255,0.5)"),
                icon_container: c("rgba(255,255,255,0.15)"),
                separator: c("rgba(254,255,255,0.1)"),
                preview: c("rgba(255,255,255,0.04)"),
                preview_border: c("rgba(255,255,255,0.1)"),
                progress_track: c("rgba(255,255,255,0.12)"),
                progress_fill: c("#FDD023"),
                checkbox: c("rgba(255,255,255,0.1)"),
                checkbox_border: c("rgba(255,255,255,0.25)"),
                checkbox_on: c("#FEFFFF"),
                checkmark: c("#000000"),
            }
        } else {
            Self {
                dark,
                overlay: c("rgba(254,255,255,0.6)"),
                card: c("#FFFFFF"),
                card_border: c("rgba(0,0,0,0.08)"),
                title: c("#000000"),
                subtitle: c("rgba(0,0,0,0.53)"),
                footnote: c("rgba(0,0,0,0.5)"),
                steps: c("rgba(0,0,0,0.3)"),
                row: c("rgba(0,0,0,0.015)"),
                row_border: c("rgba(0,0,0,0.08)"),
                row_subtitle: c("rgba(0,0,0,0.6)"),
                primary: c("rgba(0,0,0,0.85)"),
                primary_hover: c("rgba(0,0,0,0.9)"),
                primary_text: c("#FEFFFF"),
                button: c("rgba(0,0,0,0.08)"),
                button_hover: c("rgba(0,0,0,0.1)"),
                button_text: c("#000000"),
                outlined_hover: c("rgba(0,0,0,0.03)"),
                no_thanks_border: c("rgba(0,0,0,0.1)"),
                no_thanks_text: c("rgba(0,0,0,0.5)"),
                icon_container: c("rgba(0,0,0,0.03)"),
                separator: c("rgba(0,0,0,0.1)"),
                preview: c("rgba(0,0,0,0.025)"),
                preview_border: c("rgba(0,0,0,0.07)"),
                progress_track: c("rgba(0,0,0,0.08)"),
                progress_fill: c("#FDD023"),
                checkbox: c("#FFFFFF"),
                checkbox_border: c("rgba(0,0,0,0.2)"),
                checkbox_on: c("#000000"),
                checkmark: c("#FFFFFF"),
            }
        }
    }
}

pub(super) fn text(s: impl Into<String>) -> SharedString {
    SharedString::from(s.into())
}

/// The bars of the steps, filled up to this one, and "STEP n OF 7". `on_color`: over a coloured half, as the import
/// step's are.
pub fn progress(colors: &Colors, step: Step, on_color: bool) -> AnyElement {
    let track = if on_color {
        color("rgba(255,255,255,0.22)")
    } else {
        colors.progress_track
    };
    let at = step.index();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().flex().gap(px(4.)).children((0..STEPS.len()).map(|i| {
            div().w(px(22.)).h(px(3.)).rounded(px(1.5)).bg(if i <= at {
                colors.progress_fill
            } else {
                track
            })
        })))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if on_color {
                    color("rgba(255,255,255,0.6)")
                } else {
                    colors.steps
                })
                .child(super::tracked::label(&step.progress_label(), 0.2)),
        )
        .into_any_element()
}

pub fn step_title(colors: &Colors, title: &str, subtitle: Option<&str>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(26.))
                .line_height(px(31.))
                .font_weight(gpui::FontWeight::LIGHT)
                .text_color(colors.title)
                .children(
                    title
                        .split('\n')
                        .map(|line| div().child(super::tracked::label(line, -0.4))),
                ),
        )
        .when_some(subtitle, |d, s| {
            d.child(
                div()
                    .text_size(px(13.5))
                    .line_height(px(19.))
                    .text_color(colors.subtitle)
                    .child(text(s)),
            )
        })
        .into_any_element()
}

pub fn section_label(colors: &Colors, title: &str) -> AnyElement {
    div()
        .text_size(px(12.5))
        .text_color(colors.subtitle)
        .child(text(title))
        .into_any_element()
}

pub fn primary_button(
    colors: &Colors,
    id: impl Into<ElementId>,
    title: &str,
    disabled: bool,
    icon: Option<&str>,
) -> Stateful<Div> {
    let hover = colors.primary_hover;
    div()
        .id(id)
        .h(px(36.))
        .rounded(px(18.))
        .px(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .bg(colors.primary)
        .when(!disabled, |d| {
            d.hover(move |d| d.bg(hover)).active(|s| s.scale(0.98))
        })
        .when(disabled, |d| d.opacity(0.4))
        .role(gpui::Role::Button)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors.primary_text)
                .child(text(title)),
        )
        .when_some(icon, |d, icon| {
            d.child(
                Icon::new(icon)
                    .size(11.)
                    .weight(600)
                    .color(colors.primary_text),
            )
        })
}

pub fn secondary_button(
    colors: &Colors,
    id: impl Into<ElementId>,
    title: &str,
    filled: bool,
) -> Stateful<Div> {
    let hover = if filled {
        colors.button_hover
    } else {
        colors.outlined_hover
    };
    div()
        .id(id)
        .h(px(36.))
        .rounded(px(18.))
        .px(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .when(filled, |d| d.bg(colors.button))
        .when(!filled, |d| {
            d.border(px(1.)).border_color(colors.no_thanks_border)
        })
        .hover(move |d| d.bg(hover))
        .active(|s| s.scale(0.98))
        .role(gpui::Role::Button)
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if filled {
                    colors.button_text
                } else {
                    colors.no_thanks_text
                })
                .child(text(title)),
        )
}

pub fn back_button(colors: &Colors) -> Stateful<Div> {
    let hover = colors.outlined_hover;
    div()
        .id("onboarding-back")
        .size(px(36.))
        .rounded(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .border(px(1.))
        .border_color(colors.no_thanks_border)
        .hover(move |d| d.bg(hover))
        .active(|s| s.scale(0.94))
        .role(gpui::Role::Button)
        .aria_label("Back")
        .tooltip(bay_widgets::tooltip("Back"))
        .child(
            Icon::new("chevron.left")
                .size(12.)
                .weight(600)
                .color(colors.no_thanks_text),
        )
}

/// A round check, filled when on (CheckMark).
pub fn check_mark(colors: &Colors, on: bool, size: f32) -> AnyElement {
    let colors = *colors;
    div()
        .size(px(size))
        .rounded(px(size / 2.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .bg(colors.checkbox)
        .border(px(1.5))
        .border_color(colors.checkbox_border)
        .child(super::tween::selection(
            "check-selection",
            on,
            140,
            move |t| {
                div()
                    .absolute()
                    .left(px(-1.5))
                    .top(px(-1.5))
                    .size(px(size))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(colors.checkbox_on)
                    .opacity(t)
                    .scale(0.6 + 0.4 * t)
                    .child(
                        Icon::new("checkmark")
                            .size(size * 0.5)
                            .weight(700)
                            .color(colors.checkmark),
                    )
                    .into_any_element()
            },
        ))
        .into_any_element()
}

/// A choice with a title and what it does, its check on the right (CheckRow).
pub fn check_row(
    colors: &Colors,
    id: impl Into<ElementId>,
    icon: Option<&str>,
    title: &str,
    subtitle: &str,
    on: bool,
    disabled: bool,
) -> Stateful<Div> {
    let hover = colors.button;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(9.))
        .px(px(12.))
        .rounded(px(12.))
        .bg(colors.row)
        .when(!disabled, |d| d.hover(move |d| d.bg(hover)))
        .when(disabled, |d| d.opacity(0.5))
        .border(px(1.))
        .border_color(colors.row_border)
        .role(gpui::Role::CheckBox)
        .aria_label(text(title))
        .aria_description(text(subtitle))
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .when_some(icon, |d, icon| {
            d.child(
                div()
                    .size(px(28.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(colors.icon_container)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(icon).size(13.).color(colors.title)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(colors.title)
                        .child(text(title)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(15.))
                        .text_color(colors.row_subtitle)
                        .line_clamp(2)
                        .child(text(subtitle)),
                ),
        )
        .child(check_mark(colors, on, 18.))
}

/// A tile to pick: a site to pin, a search engine (SelectTile).
pub fn select_tile(
    colors: &Colors,
    id: impl Into<ElementId>,
    title: &str,
    selected: bool,
    (width, height): (f32, f32),
    full_color: bool,
    picture: AnyElement,
) -> Stateful<Div> {
    let hover = colors.button;
    let group = SharedString::from(format!("select-tile-{title}"));
    div()
        .id(id)
        .group(group.clone())
        .relative()
        .w(px(width))
        .h(px(height))
        .rounded(px(12.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .px(px(4.))
        .bg(if selected { colors.button } else { colors.row })
        .hover(move |d| d.bg(hover))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(if selected {
            colors.title
        } else {
            colors.row_border
        })
        .child(
            div()
                .when(!selected && !full_color, |d| {
                    d.opacity(0.7).group_hover(group, |d| d.opacity(1.))
                })
                .child(picture),
        )
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .truncate()
                .text_color(if selected {
                    colors.title
                } else {
                    colors.subtitle
                })
                .child(text(title)),
        )
        .when(selected, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .child(check_mark(colors, true, 14.)),
            )
        })
}

/// A round swatch of a look's colours side by side, left to right (ColorButton's dot): each colour after the first
/// is a circle that's clear up to its stripe, so the stripes keep the circle's edge.
pub fn swatch_dot(swatches: &[&str]) -> Div {
    let count = swatches.len().max(1) as f32;
    div()
        .relative()
        .flex_none()
        .rounded_full()
        .bg(color(swatches.first().copied().unwrap_or("#808080")))
        .children(swatches.iter().enumerate().skip(1).map(|(i, c)| {
            let stripe = color(c);
            let at = i as f32 / count;
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_full()
                .bg(gpui::linear_gradient(
                    90.,
                    gpui::linear_color_stop(Rgba { a: 0., ..stripe }, at),
                    gpui::linear_color_stop(stripe, at + 0.001),
                ))
        }))
}

/// The window buttons in a miniature window (PreviewTrafficLights).
pub fn traffic_lights(size: f32, gap: f32) -> Div {
    div().flex().gap(px(gap)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"]
            .map(|c| div().size(px(size)).rounded(px(size / 2.)).bg(color(c))),
    )
}

/// Fades in and rises 8 pt over 420 ms (easing out, cubic) after `delay` ms (Reveal).
pub fn reveal(step: Step, part: &str, delay: u64, child: impl IntoElement) -> AnyElement {
    let lead = delay as f32 / (delay + 420) as f32;
    div()
        .child(child)
        .with_animation(
            ElementId::Name(format!("onboarding-reveal-{}-{part}", step.name()).into()),
            gpui::Animation::new(std::time::Duration::from_millis(delay + 420)),
            move |d, t| {
                let t = ((t - lead) / (1. - lead)).clamp(0., 1.);
                let t = 1. - (1. - t).powi(3);
                d.opacity(t).relative().top(px((1. - t) * 8.))
            },
        )
        .into_any_element()
}

/// A step: its column (progress, content, buttons) beside its preview (StepLayout).
pub fn step_layout(
    colors: &Colors,
    step: Step,
    content: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    preview: AnyElement,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .child(
            div()
                .w(px(460.))
                .flex_none()
                .px(px(40.))
                .pt(px(34.))
                .pb(px(32.))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(20.))
                        .child(reveal(step, "progress", 0, progress(colors, step, false)))
                        .children(content.into_iter().enumerate().map(|(i, part)| {
                            reveal(step, &format!("content-{i}"), [60, 140][i.min(1)], part)
                        })),
                )
                .child(reveal(
                    step,
                    "actions",
                    240,
                    div().flex().items_center().gap(px(10.)).children(actions),
                )),
        )
        .child(
            div()
                .flex_1()
                .m(px(12.))
                .ml_0()
                .rounded(px(14.))
                .bg(colors.preview)
                .border(px(1.))
                .border_color(colors.preview_border)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(reveal(step, "preview", 120, preview)),
        )
        .into_any_element()
}
