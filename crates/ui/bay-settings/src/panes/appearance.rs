//! Settings › Appearance (components/settings/panes/Appearance.tsx).

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::color;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};
use serde_json::json;

use super::{choice_card, mini_window};
use crate::SettingsWindow;
use crate::controls::text_in;
use crate::controls::{group, section_header, set_setting, setting_toggle};
use crate::focus_ring::{Focus, toggled};

/// Settings › Appearance (AppearancePane): the light or dark mode, density, the window's material, the sidebar's
/// side and the address bar's place.
pub(super) fn appearance(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let form = form_colors(theme.dark);
    let accent = color(form.accent);
    let (mode, density, material, side, address, top) = {
        let s = &host.store(cx).settings;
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
        let host = host.clone();
        move |cx: &mut gpui::App| set_setting(&host, key, json!(value), cx)
    };
    let modes =
        [("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")].map(|(value, title)| {
            let radius = px(if mode == value { 6.5 } else { 8. });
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
            .aria_label(title)
            .aria_description(detail)
            .aria_toggled(toggled(selected))
            .focus_ring(theme.dark)
            .on_click(move |_, _, cx| chosen(cx))
            .child(text_in(13., &theme.text_primary).child(title))
            .child(text_in(12., &theme.text_secondary).mt(px(4.)).child(detail))
            .into_any_element()
    });
    let materials =
        [("solid", "Solid"), ("glass", "Glass")].map(|(value, title)| {
            let picture =
                if value == "glass" {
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
                        .child(div().absolute().inset_0().bg(color(if theme.dark {
                            "rgba(30,30,33,0.45)"
                        } else {
                            "rgba(235,235,237,0.45)"
                        })))
                        .child(div().absolute().inset_0().flex().child(
                            mini_window(theme.dark, None, accent).bg(gpui::transparent_black()),
                        ))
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
        let picture = side_picture(theme, value == "right", accent);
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
            let picture = address_picture(theme, value == "sidebar", accent);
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
        div()
            .mt(px(14.))
            .child(group(
                theme,
                vec![setting_toggle(
                    &host,
                    theme,
                    "adaptiveDarkMode",
                    "Adaptive Dark Mode",
                    Some("Darkens light websites while Bay is dark. Sites with their own dark style, or that ask to stay light, are left as they are. Turn it on or off for one site in Site Controls."),
                    cx,
                )],
            ))
            .into_any_element(),
        section_header(
            theme,
            "Density",
            Some("Resize sidebar rows, pinned tiles and the address field together."),
        ),
        row_of(densities.into_iter().collect()),
        section_header(
            theme,
            "Window",
            Some(if cfg!(target_os = "macos") {
                "Solid fills the window with the page\u{2019}s colour, or your space\u{2019}s when it has none. Glass lets the desktop show through it."
            } else {
                "Solid fills the window with the page\u{2019}s colour, or your space\u{2019}s when it has none. Translucent Glass is available on macOS; this platform renders an opaque surface while keeping your choice."
            }),
        ),
        row_of(materials.into_iter().collect()),
        section_header(
            theme,
            "Sidebar",
            Some(if top {
                "Tabs are across the top of the window. With tabs in the sidebar, it docks on the side you choose."
            } else if cfg!(target_os = "macos") {
                "Choose which side of the window the sidebar docks on. On the right, the page runs up to the window\u{2019}s top, and the window buttons show when you point there."
            } else {
                "Choose which side of the window the sidebar docks on."
            }),
        ),
        row_of(sides.into_iter().collect()),
    ];
    if !top {
        let mut sidebar_rows = Vec::new();
        if cfg!(target_os = "macos") {
            sidebar_rows.push(setting_toggle(
                &host,
                theme,
                "showSidebarOnOption",
                "Hold Option to show the hidden sidebar",
                Some("With the sidebar hidden (⌘S), it slides out while you hold Option and away when you let go."),
                cx,
            ));
        }
        sidebar_rows.push(setting_toggle(
            &host,
            theme,
            "hideSingleSpaceHeader",
            "Hide the space header with only one space",
            Some("With only one space, the sidebar leaves out its name and keeps your pinned tabs open. It comes back when you add a space."),
            cx,
        ));
        if bay_platform::capabilities::CURRENT.window_controls_bar {
            sidebar_rows.push(setting_toggle(
                &host,
                theme,
                "hideWindowControls",
                "Hide the window controls bar",
                Some("With the address bar in the sidebar, the page runs up to the window\u{2019}s top. Point at the top edge to show the window buttons."),
                cx,
            ));
        }
        out.push(
            div()
                .mt(px(14.))
                .child(group(theme, sidebar_rows))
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
    if bay_platform::capabilities::CURRENT.mac_integration {
        out.push(section_header(theme, "Dock", None));
        out.push(group(theme, vec![setting_toggle(
            &host, theme, "dockWindowCount", "Show window count on the Dock icon",
            Some("Counts open browser windows, including minimized windows. Little Bay windows are separate."), cx,
        )]));
    }
    if bay_platform::capabilities::CURRENT.app_icon {
        out.extend(super::app_icon::section(theme, cx));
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

/// The bars and page the sidebar and address bar pictures share: their colours, light or dark.
fn picture_inks(theme: &Theme) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    let pick = |dark: &str, light: &str| color(if theme.dark { dark } else { light });
    (
        pick("rgba(255,255,255,0.22)", "rgba(0,0,0,0.16)"),
        pick("rgba(255,255,255,0.08)", "#FFFFFF"),
        pick("#2A2A2C", "#E9E9EB"),
    )
}

/// The sidebar on one side (SidebarPositionChoice): the window buttons top left either way, faint over the page.
fn side_picture(theme: &Theme, right: bool, accent: gpui::Rgba) -> gpui::Div {
    let (bar, page, fill) = picture_inks(theme);
    div()
        .relative()
        .p(px(6.))
        .flex()
        .when(right, |d| d.flex_row_reverse())
        .gap(px(5.))
        .bg(fill)
        .child(
            traffic_lights()
                .absolute()
                .left(px(if right { 9. } else { 6. }))
                .top(px(if right { 8. } else { 5. }))
                .when(right, |d| d.opacity(0.45)),
        )
        .child(
            div()
                .w(relative(0.28))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .children((0..3).map(|i| {
                    div()
                        .h(px(5.))
                        .rounded(px(2.5))
                        .bg(if i == 0 { accent } else { bar })
                })),
        )
        .child(div().flex_1().rounded(px(4.)).bg(page))
}

/// The address bar in the sidebar or above the page (AddressBarChoice).
fn address_picture(theme: &Theme, sidebar: bool, accent: gpui::Rgba) -> gpui::Div {
    let (bar, page, fill) = picture_inks(theme);
    let field = color(if theme.dark {
        "rgba(255,255,255,0.14)"
    } else {
        "rgba(0,0,0,0.08)"
    });
    div()
        .p(px(6.))
        .flex()
        .gap(px(5.))
        .bg(fill)
        .child(
            div()
                .w(relative(0.28))
                .pt(px(if sidebar { 3. } else { 8. }))
                .flex()
                .flex_col()
                .gap(px(3.))
                .when(sidebar, |d| {
                    d.child(
                        div()
                            .h(px(8.))
                            .mb(px(2.))
                            .rounded(px(3.))
                            .bg(field)
                            .border(px(1.))
                            .border_color(accent),
                    )
                })
                .children((0..3).map(|_| div().h(px(5.)).rounded(px(2.5)).bg(bar))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .rounded(px(4.))
                .overflow_hidden()
                .bg(page)
                .when(!sidebar, |d| {
                    d.child(
                        div()
                            .h(px(13.))
                            .px(px(5.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .border_b(px(1.))
                            .border_color(field)
                            .child(div().w(px(14.)).h(px(4.)).rounded(px(2.)).bg(bar))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(7.))
                                    .rounded(px(2.5))
                                    .bg(field)
                                    .border(px(1.))
                                    .border_color(accent),
                            ),
                    )
                }),
        )
}

/// The window buttons in a miniature window (PreviewTrafficLights at size 5).
fn traffic_lights() -> gpui::Div {
    div().flex().gap(px(2.5)).children(
        ["#FF5F57", "#FEBC2E", "#28C840"].map(|c| div().size(px(5.)).rounded(px(2.5)).bg(color(c))),
    )
}
