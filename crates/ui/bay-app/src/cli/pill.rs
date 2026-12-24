//! The Control Pill: a small glass capsule over the page's foot while a command or agent controls Bay. It shows who
//! (a badge; the whole sentence is its tooltip) and a Stop button that turns terminal control off at once. A × that
//! hides the pill slides open under the pointer.

use bay_runtime::control::PillDisplay;
use bay_runtime::overlay_motion::{Curve, Presence};
use bay_theme::Theme;
use bay_theme::design::TextRole;
use bay_widgets::ui::typed;
use bay_widgets::{GlassPanel, Icon, color};
use gpui::{AnyElement, App, Role, SharedString, Window, div, prelude::*, px};

use super::socket;
use super::{state, with};

const HEIGHT: f32 = 32.;
const FOOT: f32 = 12.;
const BADGE: f32 = 20.;
const CLOSE: f32 = 20.;
/// How far the pill rises as it comes.
const RISE: f32 = 6.;
const ENTER_SECS: f64 = 0.2;
const LEAVE_SECS: f64 = 0.16;
const CLOSE_SECS: f64 = 0.14;

/// The pill as it's drawn: what it last showed stays through its exit.
#[derive(Default)]
pub(super) struct PillView {
    display: Option<PillDisplay>,
    shown: Presence,
    close: Presence,
}

impl PillView {
    fn follow(&mut self, display: Option<PillDisplay>, now: f64) {
        let shown = display.is_some();
        if display.is_some() {
            self.display = display;
        }
        let (secs, curve) = if shown {
            (ENTER_SECS, Curve::OutCubic)
        } else {
            (LEAVE_SECS, Curve::InQuad)
        };
        self.shown.set(shown, secs, curve, now);
        if !shown {
            self.close.set(false, CLOSE_SECS, Curve::OutQuad, now);
        }
    }

    fn hover(&mut self, over: bool, now: f64) {
        self.close
            .set(over && self.shown.target(), CLOSE_SECS, Curve::OutQuad, now);
    }
}

/// Renders the Control Pill while a control burst is active or lingers, and through its exit.
pub fn layer(theme: &Theme, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let enabled = state(cx).is_some_and(|s| {
        let settings = &s.shell.read(cx).store.settings;
        settings.flag("cliControl") == Some(true) && settings.flag("showControlPill") != Some(false)
    });
    let now = crate::motion::now();
    let reduced = cx.reduce_motion();
    let (display, live, shown, close, moving) = with(cx, |s| {
        let display = s.socket.pill_display().filter(|_| enabled);
        let view = &mut s.socket.pill_view;
        view.follow(display, now);
        if !view.shown.visible(now, reduced) {
            return None;
        }
        Some((
            view.display.clone()?,
            view.shown.target(),
            view.shown.value(now, reduced),
            view.close.value(now, reduced),
            view.shown.moving(now, reduced) || view.close.moving(now, reduced),
        ))
    })
    .flatten()?;
    if moving {
        window.request_animation_frame();
    }

    let badge = div()
        .id("cli-control-pill-caller")
        .tooltip(bay_widgets::tooltip(display.label.clone()))
        .child(super::marks::badge(display.caller.as_ref(), BADGE, theme));
    let stop = typed(div().id("cli-control-pill-stop"), TextRole::Support)
        .h(px(BADGE))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded(px(BADGE / 2.))
        .bg(color(&theme.url_pill))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color(&theme.text_primary))
        .role(Role::Button)
        .aria_label("Stop terminal control")
        .tooltip(bay_widgets::tooltip("Turn terminal control off"))
        .when(live, |b| b.on_click(|_, _, cx| socket::stop_from_pill(cx)))
        .child("Stop");
    // Zero-width at rest, so the pill is only as wide as what it says.
    let dismiss = div()
        .id("cli-control-pill-dismiss")
        .w(px(CLOSE * close))
        .ml(px(-6. * (1. - close)))
        .h(px(CLOSE))
        .overflow_hidden()
        .opacity(close)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CLOSE / 2.))
        .hover(|b| b.bg(color(&theme.toolbar_hover)))
        .active(|b| b.bg(color(&theme.toolbar_pressed)))
        .role(Role::Button)
        .aria_label("Hide until terminal control is turned on again")
        .tooltip(bay_widgets::tooltip("Hide"))
        .when(live, |b| b.on_click(|_, _, cx| socket::dismiss_pill(cx)))
        .child(
            Icon::new("xmark")
                .size(9.)
                .weight(600)
                .color(color(&theme.icon)),
        );
    let pill = div()
        .id("cli-control-pill")
        .role(Role::Alert)
        .aria_label(SharedString::from(display.label))
        .occlude()
        .on_hover(|over, _, cx| {
            let now = crate::motion::now();
            with(cx, |s| s.socket.pill_view.hover(*over, now));
            cx.refresh_windows();
        })
        .child(
            GlassPanel::new(theme).radius(HEIGHT / 2.).child(
                div()
                    .h(px(HEIGHT))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(badge)
                    .child(stop)
                    .child(dismiss),
            ),
        );
    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(FOOT - RISE * (1. - shown)))
            .flex()
            .justify_center()
            .opacity(shown)
            .child(pill)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_keeps_what_it_said_through_its_exit() {
        let display = PillDisplay {
            caller: None,
            label: "The bay command is controlling Bay".to_owned(),
        };
        let mut view = PillView::default();
        view.follow(Some(display.clone()), 1.0);
        assert!(view.shown.moving(1.1, false));
        view.hover(true, 2.0);
        assert_eq!(view.close.value(3.0, false), 1.0);

        view.follow(None, 4.0);
        assert!(view.shown.visible(4.1, false));
        assert_eq!(view.display, Some(display));
        assert!(!view.shown.visible(4.0 + LEAVE_SECS, false));
        assert!(!view.shown.visible(4.1, true));
        // The pointer can't open a pill that's going.
        view.hover(true, 4.1);
        assert!(!view.close.target());
    }
}
