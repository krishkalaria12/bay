//! Settings › Appearance (components/settings/panes/Appearance.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::color;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, relative,
};
use serde_json::json;

use super::{choice_card, mini_window};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, section_header, set_setting, setting_toggle};

/// Settings › Appearance (AppearancePane): the light or dark mode, density, the window's material, the sidebar's
/// side and the address bar's place.
pub(super) fn appearance(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let form = form_colors(theme.dark);
    let accent = color(form.accent);
    let (mode, density, material, side, address, top) = {
        let s = &shell.read(cx).store.settings;
        let get = |k: &str, d: &str| s.str(k).unwrap_or(d).to_owned();
        (
            get("appearance", "auto"),
            get("density", "comfortable"),
            get("windowMaterial", "solid"),
            get("sidebarPosition", "left"),
            get("addressBar", "sidebar"),
            s.str("tabLayout") == Some("top"),
        )
    };
    let set = |key: &'static str, value: &'static str| {
        let shell = shell.clone();
        move |cx: &mut gpui::App| set_setting(&shell, key, json!(value), cx)
    };
    let modes =
        [("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")].map(|(value, title)| {
            let picture = match value {
                "auto" => div()
                    .flex()
                    .child(mini_window(false, None, accent))
                    .child(mini_window(true, None, accent)),
                "light" => div().flex().child(mini_window(false, None, accent)),
                _ => div().flex().child(mini_window(true, None, accent)),
            };
            choice_card(
                format!("mode-{value}"),
                theme,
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
        let selected = density == value;
        let chosen = set("density", value);
        div()
            .id(SharedString::from(format!("density-{value}")))
            .flex_1()
            .p(px(12.))
            .rounded(px(9.))
            .border(px(if selected { 2. } else { 1. }))
            .border_color(if selected {
                accent
            } else {
                color(form.group_border)
            })
            .role(gpui::Role::RadioButton)
            .on_click(move |_, _, cx| chosen(cx))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(color(&theme.text_primary))
                    .child(title),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(detail),
            )
            .into_any_element()
    });
    let materials = [("solid", "Solid"), ("glass", "Glass")].map(|(value, title)| {
        let picture = if value == "glass" {
            div()
                .relative()
                .bg(color(if theme.dark { "#3A2F45" } else { "#D9D2EC" }))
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
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .child(mini_window(theme.dark, None, accent).opacity(0.75)),
                )
        } else {
            div().flex().child(mini_window(theme.dark, None, accent))
        };
        choice_card(
            format!("material-{value}"),
            theme,
            picture,
            title,
            material == value,
            set("windowMaterial", value),
        )
    });
    let sides = [("left", "On the left"), ("right", "On the right")].map(|(value, title)| {
        let window = mini_window(theme.dark, Some(0), accent);
        let picture = if value == "right" {
            div().flex().flex_row_reverse().child(window)
        } else {
            div().flex().child(window)
        };
        let selected = if value == "right" {
            side == "right"
        } else {
            side != "right"
        };
        choice_card(
            format!("side-{value}"),
            theme,
            picture,
            title,
            selected,
            set("sidebarPosition", value),
        )
    });
    let addresses =
        [("sidebar", "In the sidebar"), ("toolbar", "Above the page")].map(|(value, title)| {
            let field = color(if theme.dark {
                "rgba(255,255,255,0.14)"
            } else {
                "rgba(0,0,0,0.08)"
            });
            let window = mini_window(theme.dark, None, accent);
            let picture = if value == "sidebar" {
                div().relative().flex().child(window).child(
                    div()
                        .absolute()
                        .left(px(6.))
                        .top(px(4.))
                        .w(relative(0.25))
                        .h(px(8.))
                        .rounded(px(3.))
                        .bg(field)
                        .border(px(1.))
                        .border_color(accent),
                )
            } else {
                div().relative().flex().child(window).child(
                    div()
                        .absolute()
                        .right(px(10.))
                        .top(px(9.))
                        .w(relative(0.5))
                        .h(px(7.))
                        .rounded(px(2.5))
                        .bg(field)
                        .border(px(1.))
                        .border_color(accent),
                )
            };
            let selected = if value == "sidebar" {
                address == "sidebar"
            } else {
                address != "sidebar"
            };
            choice_card(
                format!("address-{value}"),
                theme,
                picture,
                title,
                selected,
                set("addressBar", value),
            )
        });
    let row_of =
        |cards: Vec<AnyElement>| div().flex().gap(px(14.)).children(cards).into_any_element();
    let mut out = vec![
        section_header(
            theme,
            "Appearance Theme",
            Some("Also in View › Appearance. Incognito windows are always dark."),
        ),
        row_of(modes.into_iter().collect()),
        section_header(
            theme,
            "Density",
            Some("Resize sidebar rows, pinned tiles and the address field together."),
        ),
        row_of(densities.into_iter().collect()),
        section_header(
            theme,
            "Window",
            Some(
                "Solid fills the window with the page\u{2019}s colour, or your space\u{2019}s when it has none. Glass lets the desktop show through it.",
            ),
        ),
        row_of(materials.into_iter().collect()),
        section_header(
            theme,
            "Sidebar",
            Some(if top {
                "Tabs are across the top of the window. With tabs in the sidebar, it docks on the side you choose."
            } else {
                "Choose which side of the window the sidebar docks on. On the right, the page runs up to the window\u{2019}s top, and the window buttons show when you point there."
            }),
        ),
        row_of(sides.into_iter().collect()),
    ];
    if !top {
        out.push(
            div()
                .mt(px(14.))
                .child(group(
                    theme,
                    vec![
                        setting_toggle(
                            &shell,
                            theme,
                            "showSidebarOnOption",
                            "Hold Option to show the hidden sidebar",
                            Some("With the sidebar hidden (⌘S), it slides out while you hold Option and away when you let go."),
                            cx,
                        ),
                        setting_toggle(
                            &shell,
                            theme,
                            "hideSingleSpaceHeader",
                            "Hide the space header with only one space",
                            Some("With only one space, the sidebar leaves out its name and keeps your pinned tabs open. It comes back when you add a space."),
                            cx,
                        ),
                    ],
                ))
                .into_any_element(),
        );
    }
    out.push(section_header(
        theme,
        "Address Bar",
        Some(if top {
            "Tabs are across the top of the window, so the address bar stays in the toolbar. Also in View › Show Address Bar in Sidebar."
        } else {
            "Choose where the address bar appears. When the sidebar is hidden, it moves above the page. Also in View › Show Address Bar in Sidebar."
        }),
    ));
    out.push(row_of(addresses.into_iter().collect()));
    out.extend(super::app_icon::section(theme, cx));
    out
}
