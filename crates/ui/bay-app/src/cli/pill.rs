//! The Control Pill: a small panel of tools over the page's foot while a command or agent controls Bay. It shows who
//! (a badge; the whole sentence is its tooltip) and a Stop button that turns terminal control off at once. A × that
//! hides the pill slides open under the pointer.

use bay_runtime::control::PillDisplay;
use bay_runtime::overlay_motion::{Curve, Presence};
use bay_theme::Theme;
use bay_theme::design::{motion, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::ui::{Button, ButtonSize, IconButton, IconButtonSize, Surface, surface_look};
use gpui::{AnyElement, App, Role, SharedString, Window, div, prelude::*, px};

use super::socket;
use super::{state, with};

const FOOT: f32 = space::ROW;
const BADGE: f32 = 20.;
/// How far the pill rises as it comes.
const RISE: f32 = 6.;
const ENTER_SECS: f64 = motion::PANEL;
const LEAVE_SECS: f64 = motion::SWITCH;
const CLOSE_SECS: f64 = motion::SWITCH;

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

    let look = surface_look(SurfaceRole::Popover, theme, window);
    let r = &look.roles;
    let badge = div()
        .id("cli-control-pill-caller")
        .tooltip(bay_widgets::tooltip(display.label.clone()))
        .child(super::marks::badge(display.caller.as_ref(), BADGE, theme));
    let stop = Button::new("cli-control-pill-stop", "Stop", r)
        .size(ButtonSize::Small)
        .when(live, |b| b.on_click(|_, _, cx| socket::stop_from_pill(cx)));
    let dismiss = IconButton::new("cli-control-pill-dismiss", "xmark", "Hide", r)
        .size(IconButtonSize::Small)
        .when(live, |b| b.on_click(|_, _, cx| socket::dismiss_pill(cx)));
    // Zero-width at rest, so the pill is only as wide as what it says.
    let dismiss = div()
        .w(px(IconButtonSize::Small.side() * close))
        .ml(px(-space::LABEL * (1. - close)))
        .overflow_hidden()
        .opacity(close)
        .when(close > 0., |d| d.child(dismiss));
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
            Surface::new("cli-control-pill-surface", &look)
                .shown(shown)
                .child(
                    div()
                        .p(px(space::TIGHT))
                        .pl(px(space::LABEL))
                        .flex()
                        .items_center()
                        .gap(px(space::LABEL))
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
