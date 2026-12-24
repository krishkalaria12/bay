//! Settings › Appearance.

use super::{choice_card, choice_cards};
use crate::SettingsWindow;
use crate::artwork::{glass_window, mini_window, mode_window};
use crate::controls::{next_group, section_header, set_setting, setting_toggle};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, corner};
use bay_widgets::ui::RadioCard;
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use serde_json::json;

/// The light or dark mode, density, the window's material, and the app's icon.
pub(super) fn appearance(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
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
        ("comfortable", "Comfortable", "Roomier rows, larger icons"),
        ("compact", "Compact", "Fits more tabs in the sidebar"),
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
    let materials = [("solid", "Solid"), ("glass", "Glass")].map(|(value, title)| {
        let picture = if value == "glass" {
            glass_window(roles)
        } else {
            div().flex().child(mini_window(roles))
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
                    "Darkens light websites while Bay is dark. Change it for one site in Site Controls.",
                ),
                cx,
            )],
        ),
        section_header(
            roles,
            Setting::Density,
            Some("The size of sidebar rows, pinned tiles and the address field."),
        ),
        choice_cards(densities.into_iter().collect()),
        section_header(
            roles,
            Setting::WindowMaterial,
            Some(if cfg!(target_os = "macos") {
                "Solid takes the page’s color, or your space’s. Glass lets the desktop show through, unless Reduce Transparency is on."
            } else {
                "Solid takes the page’s color, or your space’s. Glass stays opaque on this system."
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
                Some("With tabs across the top, the tab bar takes the page\u{2019}s color."),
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
                Some("Counts minimized windows too, but not Little Bay’s."),
                cx,
            )],
        ));
    }
    out
}
