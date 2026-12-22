//! Floating Control Pill ("<Caller> is controlling Bay · Stop") overlaid at the bottom center of
//! browser windows whenever a CLI/agent connection is actively driving Bay.
//!
//! Overlays the page without resizing it. Clicking **Stop** immediately turns off terminal control
//! and terminates active control connections.

use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{AnyElement, App, MouseButton, Role, SharedString, div, prelude::*, px};

use super::socket;
use super::{state, with};

/// Renders the floating Control Pill if an active or lingering control burst is visible.
pub fn layer(theme: &Theme, cx: &mut App) -> Option<AnyElement> {
    let enabled = state(cx).is_some_and(|s| {
        let settings = &s.shell.read(cx).store.settings;
        settings.flag("cliControl") == Some(true) && settings.flag("showControlPill") != Some(false)
    });
    if !enabled {
        return None;
    }
    let compact = state(cx)
        .is_some_and(|s| s.shell.read(cx).store.settings.flag("compactCliPill") == Some(true));
    let display = with(cx, |s| s.socket.pill_display()).flatten()?;

    let border = if theme.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.10)"
    };
    let surface = if cfg!(target_os = "macos") {
        if theme.dark {
            "rgba(36,35,38,0.90)"
        } else {
            "rgba(255,255,255,0.92)"
        }
    } else if theme.dark {
        "#242326"
    } else {
        "#FFFFFF"
    };
    let stop_bg = if theme.dark {
        "rgba(239,68,68,0.22)"
    } else {
        "rgba(220,38,38,0.12)"
    };
    let stop_fg = if theme.dark { "#FCA5A5" } else { "#B91C1C" };

    let pill = gpui::visual_effect(gpui::VisualEffectMaterial::HudWindow)
        .blending(gpui::VisualEffectBlending::WithinWindow)
        .state(gpui::VisualEffectState::Active)
        .id("cli-control-pill")
        .px(px(12.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(999.))
        .bg(color(surface))
        .border(px(0.5))
        .border_color(color(border))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., if theme.dark { 0.42 } else { 0.14 }),
            offset: gpui::point(px(0.), px(6.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }])
        .role(Role::Status)
        .aria_label(SharedString::from(display.compact_tooltip))
        .occlude()
        .child(
            div()
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new("terminal").size(13.).color(color(&theme.accent))),
        )
        .when(!compact, |row| {
            row.child(
                div()
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(color(&theme.text_primary))
                    .child(SharedString::from(display.label)),
            )
        })
        .child(
            div()
                .id("cli-control-pill-stop")
                .cursor_pointer()
                .px(px(9.))
                .py(px(3.))
                .rounded(px(999.))
                .bg(color(stop_bg))
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(stop_fg))
                .role(Role::Button)
                .aria_label("Stop terminal control")
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                    socket::stop_from_pill(cx);
                })
                .child("Stop"),
        )
        .child(
            div()
                .id("cli-control-pill-dismiss")
                .cursor_pointer()
                .size(px(18.))
                .rounded(px(999.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .role(Role::Button)
                .aria_label("Hide control pill")
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                    socket::dismiss_pill(cx);
                })
                .child("×"),
        );

    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(18.))
            .flex()
            .justify_center()
            .child(pill)
            .into_any_element(),
    )
}
