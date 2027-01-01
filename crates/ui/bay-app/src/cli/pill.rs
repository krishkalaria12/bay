//! Terminal control at the foot of the page. Only native sessions have an independently
//! revocable connection. DevTools reports an aggregate count and always keeps Stop all.

use bay_runtime::control::PillDisplay;
use bay_runtime::overlay_motion::{Curve, Presence};
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, motion, space};
use bay_theme::surface::SurfaceRole;
use bay_widgets::ui::{
    Button, ButtonSize, IconButton, IconButtonSize, Surface, surface_look, text,
};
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
    expanded_in: Option<gpui::AnyWindowHandle>,
    selected: Option<u64>,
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
            self.expanded_in = None;
            self.selected = None;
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
        .child(super::marks::badge(
            display.caller.as_ref(),
            BADGE,
            theme,
            cx,
        ));
    let s = state(cx)?;
    let sh = s.shell.read(cx);
    let public = sh
        .store
        .windows
        .values()
        .any(|w| !w.incognito && sh.window_handle(&w.id) == Some(window.window_handle()));
    let sessions = s.socket.pill.sessions();
    let count = sessions.len() as u64 + s.socket.pill.devtools_count();
    let expanded = s.socket.pill_view.expanded_in == Some(window.window_handle());
    let details = (expanded && live && count > 0).then(|| session_list(r, public, cx));
    let selector = (count > 0).then(|| {
        let label = if count == 1 {
            sessions
                .keys()
                .next()
                .map_or_else(|| "DevTools".to_owned(), |id| format!("Session #{id}"))
        } else {
            format!("{count} sessions")
        };
        Button::new("cli-control-sessions", label, r)
            .size(ButtonSize::Small)
            .icon(if expanded {
                "chevron.down"
            } else {
                "chevron.up"
            })
            .tip("Show automation sessions")
            .on_click(move |_, window, cx| {
                with(cx, |s| {
                    let view = &mut s.socket.pill_view;
                    view.expanded_in = (!expanded).then(|| window.window_handle());
                    view.selected = s.socket.pill.sessions().keys().next().copied();
                });
                cx.refresh_windows();
            })
    });
    let stop = Button::new("cli-control-pill-stop", "Stop all", r)
        .tip("Disconnect all sessions and turn off terminal control")
        .size(ButtonSize::Small)
        .when(live, |b| {
            b.on_click(move |_, _, cx| socket::stop_from_pill(public, cx))
        });
    let dismiss = IconButton::new("cli-control-pill-dismiss", "xmark", "Hide", r)
        .size(IconButtonSize::Small)
        .when(live, |b| {
            b.on_click(move |_, _, cx| socket::dismiss_pill(public, cx))
        });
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
                    div().flex().flex_col().children(details).child(
                        div()
                            .p(px(space::TIGHT))
                            .pl(px(space::LABEL))
                            .flex()
                            .items_center()
                            .gap(px(space::LABEL))
                            .child(badge)
                            .children(selector)
                            .child(stop)
                            .child(dismiss),
                    ),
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

fn session_list(r: &Roles, public: bool, cx: &App) -> gpui::Div {
    let mut panel = div()
        .w(px(316.))
        .p(px(space::SMALL))
        .flex()
        .flex_col()
        .gap(px(space::TIGHT));
    let Some(s) = state(cx) else { return panel };
    let b = &s.shell.read(cx).store;
    let sessions = s.socket.pill.sessions();
    let selected = s.socket.pill_view.selected;
    let mut list = div()
        .id("cli-sessions-list")
        .max_h(px(164.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(space::TIGHT));
    for (&id, session) in sessions {
        let name = session
            .caller
            .as_ref()
            .map_or("The bay command", |caller| &caller.name);
        let label = format!("#{id} · {name}");
        list = list.child(
            div().flex_none().child(
                Button::new(SharedString::from(format!("cli-session-{id}")), label, r)
                    .size(ButtonSize::Small)
                    .when(selected == Some(id), |button| button.icon("checkmark"))
                    .on_click(move |_, _, cx| {
                        with(cx, |s| s.socket.pill_view.selected = Some(id));
                        cx.refresh_windows();
                    }),
            ),
        );
    }
    panel = panel.child(list);
    let aggregate = s.socket.pill.devtools_count();
    if aggregate > 0 {
        panel = panel.child(text(
            TextRole::Support,
            r.text_second,
            format!("DevTools ({aggregate}) · Stop all only"),
        ));
    }
    if let Some(id) = selected
        && let Some(session) = sessions.get(&id)
    {
        let mut tabs = div()
            .id(SharedString::from(format!("cli-session-tabs-{id}")))
            .max_h(px(96.))
            .overflow_y_scroll();
        let mut count = 0;
        for tab in session
            .tabs
            .iter()
            .filter_map(|id| b.tabs.get(id))
            .filter(|tab| bay_runtime::control::is_public_tab(b, tab))
        {
            count += 1;
            if public {
                tabs = tabs.child(text(TextRole::Support, r.text_second, tab.label()).truncate());
            }
        }
        panel = panel
            .child(text(
                TextRole::Label,
                r.text,
                format!("Session #{id} · Tabs controlled ({count})"),
            ))
            .when(public && count > 0, |panel| panel.child(tabs))
            .child(
                Button::new(
                    SharedString::from(format!("cli-disconnect-{id}")),
                    "Disconnect this session",
                    r,
                )
                .size(ButtonSize::Small)
                .on_click(move |_, _, cx| socket::disconnect_from_pill(id, public, cx)),
            )
            .child(text(
                TextRole::Support,
                r.text_second,
                "Tabs stay open. This client can reconnect.",
            ));
    }
    panel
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
