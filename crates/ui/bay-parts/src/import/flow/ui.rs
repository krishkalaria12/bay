//! Shared import UI widgets and reveal motion used by onboarding and import surfaces.

use std::time::Duration;

use bay_runtime::import_flow::{self as logic, Status, Step, kind_symbol, listed, short_name};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::Icon;
use bay_widgets::ui::{Spinner, Surface, ink, solid_look, text};
use gpui::{
    Animation, AnimationExt, AnyElement, ElementId, IntoElement, ParentElement, Rgba, SharedString,
    Styled, div, img, px,
};

use super::ImportFlow;

impl ImportFlow {
    /// A browser's bundled icon, or a centered globe in `fallback_color`.
    pub fn browser_icon_view(id: &str, size: f32, fallback_color: Rgba) -> AnyElement {
        if let Some(image) = crate::import::browser_icon(id) {
            return img(image).size(px(size)).into_any_element();
        }
        div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new("globe").size(size * 0.6).color(fallback_color))
            .into_any_element()
    }

    /// Each import kind's status as a pill (spinner while active, checkmark/warning when settled).
    pub fn kind_pills(roles: &Roles, status: &[(String, Status)]) -> AnyElement {
        let r = *roles;
        div()
            .mt(px(space::BLOCK))
            .max_w(px(440.))
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(space::LABEL))
            .children(logic::KINDS.iter().filter_map(move |(kind, title, _)| {
                let st = status.iter().find(|(k, _)| k == kind)?.1;
                let words = if st == Status::Pending {
                    r.text_faint
                } else {
                    r.text
                };
                let bg = if st == Status::Active {
                    r.control_pressed
                } else {
                    r.control
                };
                let mark = if st == Status::Active {
                    Spinner::new(r.text)
                        .size(TextRole::Support.size())
                        .into_any_element()
                } else {
                    let sym = match st {
                        Status::Done => "checkmark",
                        Status::Failed => "exclamationmark.triangle.fill",
                        _ => kind_symbol(kind),
                    };
                    let col = if st == Status::Failed {
                        r.problem
                    } else {
                        words
                    };
                    Icon::new(sym)
                        .size(TextRole::Badge.size())
                        .weight(600)
                        .color(ink(col))
                        .into_any_element()
                };
                Some(
                    div()
                        .h(px(26.))
                        .rounded_full()
                        .px(px(space::ITEM))
                        .flex()
                        .items_center()
                        .gap(px(space::LABEL))
                        .bg(ink(bg))
                        .child(mark)
                        .child(text(TextRole::Support, words, *title)),
                )
            }))
            .into_any_element()
    }

    /// Compact toast showing background import progress or completion summary.
    pub fn status_toast(&self, theme: &Theme) -> AnyElement {
        let name = self
            .source
            .as_ref()
            .map_or("your browser", |s| short_name(&s.name));
        let (moving, failed) = (self.step == Step::Progress, !self.failures.is_empty());
        let summary = self.counts.summary();
        let words = if moving {
            format!("Moving in from {name}…")
        } else if failed {
            format!("Some of your things from {name} didn’t make it.")
        } else if !summary.is_empty() {
            format!("{} came along.", listed(&summary))
        } else {
            format!("Moved in from {name}.")
        };
        let look = solid_look(SurfaceRole::Toast, theme);
        let r = look.roles;
        let mark = if moving {
            Spinner::new(r.icon).into_any_element()
        } else {
            let (sym, col) = if failed {
                ("exclamationmark.triangle.fill", r.problem)
            } else {
                ("checkmark", r.icon)
            };
            Icon::new(sym)
                .size(TextRole::Body.size())
                .color(ink(col))
                .into_any_element()
        };
        Surface::new("onboarding-import-status", &look)
            .child(
                div()
                    .px(px(space::ROW))
                    .py(px(space::LABEL))
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(mark)
                    .child(
                        text(TextRole::Label, r.text, words)
                            .max_w(px(560.))
                            .truncate(),
                    ),
            )
            .into_any_element()
    }

    /// Fades in and rises `rise` pt over `duration_ms` (cubic ease-out) after `delay_ms`.
    pub fn reveal_rise(
        id: SharedString,
        delay_ms: u64,
        duration_ms: u64,
        rise: f32,
        use_margin: bool,
        child: impl IntoElement,
    ) -> AnyElement {
        let total = delay_ms + duration_ms;
        let lead = delay_ms as f32 / total as f32;
        div()
            .child(child)
            .with_animation(
                ElementId::Name(id),
                Animation::new(Duration::from_millis(total)),
                move |d, t| {
                    let p = ((t - lead) / (1. - lead)).clamp(0., 1.);
                    let eased = 1. - (1. - p).powi(3);
                    let d = d.opacity(eased);
                    if use_margin {
                        d.mt(px((1. - eased) * rise))
                    } else {
                        d.relative().top(px((1. - eased) * rise))
                    }
                },
            )
            .into_any_element()
    }
}
