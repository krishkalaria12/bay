//! Settings › Appearance.

use super::{choice_card, choice_cards, mini_window};
use crate::SettingsWindow;
use crate::controls::{next_group, section_header, set_setting, setting_toggle};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, corner};
use bay_widgets::color;
use bay_widgets::ui::{RadioCard, ink};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, relative};
use serde_json::json;

/// The light or dark mode, density, the window's material, and the app's icon.
pub(super) fn appearance(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let accent = ink(roles.accent);
    let (mode, density, material) = {
        let s = &host.store(cx).settings;
        let get = |k: &str, d: &str| s.str(k).unwrap_or(d).to_owned();
        (
            get("appearance", "auto"),
            get("density", "comfortable"),
            get("windowMaterial", "solid"),
        )
    };
    let set = |key: &'static str, value: &'static str| {
        let host = host.clone();
        move |cx: &mut gpui::App| set_setting(&host, key, json!(value), cx)
    };
    let modes =
        [("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")].map(|(value, title)| {
            // Inside the picture's edge.
            let radius = px(corner::CONTROL - 1.);
            let picture = match value {
                "auto" => div()
                    .flex()
                    .child(mode_window(false).rounded_l(radius))
                    .child(mode_window(true).rounded_r(radius)),
                "light" => div().flex().child(mode_window(false).rounded(radius)),
                _ => div().flex().child(mode_window(true).rounded(radius)),
            };
            choice_card(
                format!("mode-{value}"),
                roles,
                picture,
                title,
                mode == value,
                set("appearance", value),
            )
        });
    let densities = [
        (
            "comfortable",
            "Comfortable",
            "36-point rows, 16-point icons",
        ),
        ("compact", "Compact", "30-point rows, 14-point icons"),
    ]
    .map(|(value, title, detail)| {
        let chosen = set("density", value);
        RadioCard::new(
            SharedString::from(format!("density-{value}")),
            title,
            density == value,
            roles,
        )
        .detail(detail)
        .on_click(move |_, _, cx| chosen(cx))
        .into_any_element()
    });
    let materials =
        [("solid", "Solid"), ("glass", "Glass")].map(|(value, title)| {
            let picture =
                if value == "glass" {
                    div()
                        .relative()
                        .bg(color(if roles.dark { "#3A2F45" } else { "#D9D2EC" }))
                        .child(
                            div()
                                .absolute()
                                .left(px(-18.))
                                .top(px(-20.))
                                .size(px(90.))
                                .rounded(px(45.))
                                .bg(color("#E58BB073")),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(30.))
                                .bottom(px(-36.))
                                .size(px(90.))
                                .rounded(px(45.))
                                .bg(color("#6FA8F266")),
                        )
                        .child(div().absolute().inset_0().bg(color(if roles.dark {
                            "rgba(30,30,33,0.45)"
                        } else {
                            "rgba(235,235,237,0.45)"
                        })))
                        .child(div().absolute().inset_0().flex().child(
                            mini_window(roles.dark, None, accent).bg(gpui::transparent_black()),
                        ))
                } else {
                    div().flex().child(mini_window(roles.dark, None, accent))
                };
            choice_card(
                format!("material-{value}"),
                roles,
                picture,
                title,
                material == value,
                set("windowMaterial", value),
            )
        });
    let mut out = vec![
        section_header(
            roles,
            Setting::Appearance,
            Some("Also in View › Appearance. Incognito windows are always dark."),
        ),
        choice_cards(modes.into_iter().collect()),
        next_group(
            roles,
            vec![setting_toggle(
                &host,
                roles,
                "adaptiveDarkMode",
                Setting::AdaptiveDarkMode,
                Some(
                    "Darkens light websites while Bay is dark. Sites with their own dark style, or that ask to stay light, are left as they are. Turn it on or off for one site in Site Controls.",
                ),
                cx,
            )],
        ),
        section_header(
            roles,
            Setting::Density,
            Some("Resize sidebar rows, pinned tiles and the address field together."),
        ),
        choice_cards(densities.into_iter().collect()),
        section_header(
            roles,
            Setting::WindowMaterial,
            Some(if cfg!(target_os = "macos") {
                "Solid fills the window with the page\u{2019}s color, or your space\u{2019}s when it has none. Glass lets the desktop show through it."
            } else {
                "Solid fills the window with the page\u{2019}s color, or your space\u{2019}s when it has none. Translucent Glass is available on macOS; this platform renders an opaque surface while keeping your choice."
            }),
        ),
        choice_cards(materials.into_iter().collect()),
        next_group(
            roles,
            vec![setting_toggle(
                &host,
                roles,
                "extendWebsiteColor",
                Setting::ExtendWebsiteColor,
                Some("With tabs across the top, the tab bar takes the page's color."),
                cx,
            )],
        ),
    ];
    if bay_platform::capabilities::CURRENT.app_icon {
        out.extend(super::app_icon::section(roles, cx));
    }
    if bay_platform::capabilities::CURRENT.mac_integration {
        out.push(next_group(
            roles,
            vec![setting_toggle(
                &host,
                roles,
                "dockWindowCount",
                Setting::DockWindowCount,
                Some(
                    "Counts open browser windows, including minimized windows. Little Bay windows are separate.",
                ),
                cx,
            )],
        ));
    }
    out
}

/// A window in miniature for the appearance modes, light or dark: a sidebar's rows beside a page (MiniWindow).
fn mode_window(dark: bool) -> gpui::Div {
    let bar = color(if dark {
        "rgba(255,255,255,0.2)"
    } else {
        "rgba(0,0,0,0.12)"
    });
    div()
        .flex_1()
        .h_full()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(color(if dark { "#2B2226" } else { "#EDE6EA" }))
        .child(
            div()
                .w(relative(0.24))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|_| div().h(px(5.)).rounded(px(2.5)).bg(bar))),
        )
        .child(
            div()
                .flex_1()
                .rounded(px(4.))
                .bg(color(if dark { "#1A1618" } else { "#FFFFFF" })),
        )
}
