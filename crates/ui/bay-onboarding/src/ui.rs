//! Setup's frame: how far along it is, a step's title, and the layout of a step beside its picture.

use bay_runtime::onboarding::{STEPS, Step};
use bay_state::model::Space;
use bay_theme::Rgba;
use bay_theme::design::{self, MARK_CONTRAST, Roles, TextRole, corner, space};
use bay_widgets::ui::{PictureInks, ink, text};
use bay_widgets::{color, motion};
use gpui::{
    AnimationExt, AnyElement, App, Div, ElementId, IntoElement, ParentElement, SharedString,
    Styled, Window, div, px,
};

/// What setup's motions are kept under (bay_widgets::motion).
pub const MOTION: &str = "onboarding";

/// Where a step's column starts on the card, from its left and its top.
pub const START: (f32, f32) = (40., 34.);

/// A space's own color: its theme's first, or its preset's.
pub fn space_color(space: Option<&Space>) -> String {
    space
        .and_then(|s| s.theme.as_ref()?.as_ref()?.colors.first().cloned())
        .unwrap_or_else(|| {
            bay_theme::space_color(space.map_or("", |s| s.color.as_str()))
                .swatch
                .to_owned()
        })
}

/// The colors the steps' bars and their count are drawn in.
#[derive(Clone, Copy)]
pub struct ProgressInks {
    pub track: gpui::Rgba,
    pub fill: Rgba,
    pub label: Rgba,
}

impl ProgressInks {
    /// On the card: filled with the space's color, brought toward the text's until it shows.
    pub fn of_space(space: Option<&Space>, roles: &Roles) -> Self {
        const SHADES: u8 = 10;
        let own = bay_theme::parse_color(&space_color(space)).unwrap_or(roles.accent);
        let fill = (0..=SHADES)
            .map(|shade| {
                let toward_text = Rgba {
                    a: f32::from(shade) / f32::from(SHADES),
                    ..roles.text
                };
                design::over(toward_text, own)
            })
            .find(|&fill| design::contrast(fill, roles.ground[0]) >= MARK_CONTRAST)
            .unwrap_or(roles.text);
        Self {
            track: PictureInks::new(roles).bar,
            fill,
            label: roles.text_second,
        }
    }

    /// On a colored picture, where a space's color might not show.
    pub fn on_color(roles: &Roles) -> Self {
        Self {
            track: ink(roles.track),
            fill: roles.text,
            label: roles.text_second,
        }
    }
}

/// The bars of the steps, filled up to this one, and which it is. They fill and empty from where they stand.
pub fn progress(step: Step, inks: ProgressInks, window: &mut Window, cx: &mut App) -> AnyElement {
    const BAR: (f32, f32) = (22., 3.);
    let target = (step.index() + 1) as f64;
    let filled = motion::timing(
        MOTION,
        "progress",
        target,
        target,
        (design::motion::TRAVEL, 0., motion::QUAD_OUT),
        cx,
    );
    if motion::moving(MOTION, cx) {
        window.request_animation_frame();
    }
    div()
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .child(
            div()
                .flex()
                .gap(px(space::TIGHT))
                .children((0..STEPS.len()).map(|i| {
                    let full = (filled - i as f32).clamp(0., 1.);
                    div()
                        .w(px(BAR.0))
                        .h(px(BAR.1))
                        .rounded_full()
                        .bg(inks.track)
                        .child(
                            div()
                                .w(px(BAR.0 * full))
                                .h_full()
                                .rounded_full()
                                .bg(ink(inks.fill)),
                        )
                })),
        )
        .child(text(TextRole::Badge, inks.label, step.progress_label()))
        .into_any_element()
}

pub fn step_title(roles: &Roles, title: &str, subtitle: &str) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(space::ITEM))
        .child(text(TextRole::Welcome, roles.text, title))
        .child(text(TextRole::Body, roles.text_second, subtitle))
        .into_any_element()
}

/// The window buttons in a miniature window (PreviewTrafficLights).
pub fn traffic_lights(size: f32, gap: f32) -> Div {
    div().flex().gap(px(gap)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"].map(|c| div().size(px(size)).rounded_full().bg(color(c))),
    )
}

/// Fades in and rises 8 pt over 420 ms (easing out, cubic) after `delay` ms (Reveal).
fn reveal(step: Step, part: &str, delay: u64, child: impl IntoElement) -> AnyElement {
    let lead = delay as f32 / (delay + 420) as f32;
    div()
        .child(child)
        .with_animation(
            ElementId::Name(SharedString::from(format!(
                "onboarding-reveal-{}-{part}",
                step.name()
            ))),
            gpui::Animation::new(std::time::Duration::from_millis(delay + 420)),
            move |d, t| {
                let t = ((t - lead) / (1. - lead)).clamp(0., 1.);
                let t = 1. - (1. - t).powi(3);
                d.opacity(t).relative().top(px((1. - t) * 8.))
            },
        )
        .into_any_element()
}

/// What a step shows: its title, what there is to choose, its buttons, and a picture of the choices.
pub struct StepParts {
    pub title: AnyElement,
    pub choices: AnyElement,
    pub actions: Vec<AnyElement>,
    pub picture: AnyElement,
}

/// A step: its column (progress, title, choices, buttons) beside its picture (StepLayout). The progress stays put
/// while the rest of a new step comes in.
pub fn step_layout(
    roles: &Roles,
    step: Step,
    progress: AnyElement,
    parts: StepParts,
) -> AnyElement {
    let buttons = div()
        .flex()
        .items_center()
        .gap(px(space::ITEM))
        .children(parts.actions);
    div()
        .size_full()
        .flex()
        .child(
            div()
                .w(px(460.))
                .flex_none()
                .px(px(START.0))
                .pt(px(START.1))
                .pb(px(space::WIDE))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::GROUP))
                        .child(progress)
                        .child(reveal(step, "content-0", 60, parts.title))
                        .child(reveal(step, "content-1", 140, parts.choices)),
                )
                .child(reveal(step, "actions", 240, buttons)),
        )
        .child(
            div()
                .flex_1()
                .m(px(space::ROW))
                .ml_0()
                .rounded(px(corner::nested(corner::PALETTE, space::ROW)))
                .bg(ink(roles.group))
                .border(px(1.))
                .border_color(ink(roles.group_edge))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(reveal(step, "preview", 120, parts.picture)),
        )
        .into_any_element()
}
