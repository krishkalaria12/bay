//! Settings › Appearance.

use super::{choice_card, choice_cards};
use crate::SettingsWindow;
use crate::artwork::{glass_window, mini_window, mode_window};
use crate::controls::{next_group, row, section_header, set_setting, setting_toggle};
use bay_runtime::mods::{SYSTEM_FONTS, font_name};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, corner};
use bay_widgets::MenuItem;
use bay_widgets::fonts;
use bay_widgets::ui::{ButtonSize, RadioCard, Select};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use serde_json::json;

/// Bay's own font first, the system's other faces, then every installed font. They're listed as the menu opens.
fn font_row(view: &SettingsWindow, roles: &Roles, cx: &Context<SettingsWindow>) -> AnyElement {
    const NAME: &str = "Interface font";
    let b = view.host.store(cx);
    let current = b
        .settings
        .str("interfaceFont")
        .unwrap_or_default()
        .to_owned();
    let is_missing = !current.is_empty() && fonts::family(&current, cx).is_none();
    let about = if bay_theme::window_style(b, None).font.is_some() {
        "A mod sets the font now. This one shows when the mod is off."
    } else if is_missing {
        "This font isn’t on your computer, so Bay uses the system’s."
    } else {
        "For Bay’s own windows. Websites and code keep their fonts."
    };
    let shown = match current.as_str() {
        "" => "System",
        font => font_name(font),
    };
    let host = view.host.clone();
    let control = Select::new("setting-interfaceFont", NAME, shown.to_owned(), roles)
        .size(ButtonSize::Small)
        .about(Some(SharedString::from(about)))
        .on_click(move |_, window, cx| {
            let item = |value: &str, title: &str| {
                MenuItem::action(format!("font:{value}"), title.to_owned())
                    .checked(value == current)
            };
            let faces = SYSTEM_FONTS
                .iter()
                .filter(|(word, _)| fonts::family(word, cx).is_some());
            let items = std::iter::once(item("", "System"))
                .chain(faces.map(|(word, name)| item(word, name)))
                .chain([MenuItem::separator()])
                .chain(fonts::installed(cx).iter().map(|name| item(name, name)))
                .collect();
            let host = host.clone();
            bay_platform::menus::show(window, items, cx, move |answer, cx| {
                if let Ok(Some(choice)) = answer
                    && let Some(font) = choice.strip_prefix("font:")
                {
                    set_setting(&host, "interfaceFont", json!(font), cx);
                }
            });
        })
        .into_any_element();
    row(roles, Setting::InterfaceFont, Some(about), Some(control))
}

/// The light or dark mode, density, the font, the window's material, and the app's icon.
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
            get("windowMaterial", ""),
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
        next_group(
            roles,
            vec![
                crate::controls::setting_pop_up(
                    &host,
                    roles,
                    "interfaceScale",
                    Setting::InterfaceScale,
                    Some(
                        "Enlarges Bay’s text and controls on this device. Website zoom stays the same.",
                    ),
                    &[("100", "100%"), ("110", "110%"), ("125", "125%")],
                    cx,
                ),
                font_row(view, roles, cx),
            ],
        ),
        section_header(
            roles,
            Setting::WindowMaterial,
            Some(if cfg!(target_os = "macos") {
                "Both take your space’s color, or the page’s. Glass also lets the desktop show through, unless Reduce Transparency is on."
            } else {
                "Both take your space’s color, or the page’s. Glass stays opaque on this system."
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
