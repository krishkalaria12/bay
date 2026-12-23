//! Settings › Extensions & Apps' own rows: every Boost on or off, and the bay command's install and control.

use crate::settings::SettingsWindow;
use bay_runtime::boosts_doc;
use bay_runtime::settings_nav::Setting;
use bay_settings::controls::{group, page_row, row, section_header, setting_toggle};
use bay_settings::kit;
use bay_theme::design::{Roles, space};
use bay_widgets::ui::Switch;
use gpui::{AnyElement, Context, div, prelude::*, px};

/// The Boosts row, with Show Boosts and the switch.
pub(super) fn boosts(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    crate::library::start(cx);
    let (on, count) = crate::library::state(cx)
        .map(|s| (s.boosts.on(), s.boosts.rows().len()))
        .unwrap_or((true, 0));
    let show = kit::action(
        "apps-boosts",
        "Show Boosts",
        kit::Kind::Normal,
        true,
        roles,
        move |_, _, cx| {
            crate::library::open_library_page(
                &crate::library_host::host(&super::shell(cx)),
                None,
                Some("boosts"),
                cx,
            )
        },
    );
    let switch = Switch::new("setting-boosts", Setting::Boosts.title(), on, roles)
        .on_click(move |_, _, cx| {
            crate::library::change_boosts(cx, |d| {
                d.set_on(!on);
                true
            });
        })
        .into_any_element();
    vec![row(
        roles,
        Setting::Boosts,
        Some(&boosts_doc::description(count)),
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(show)
                .child(switch)
                .into_any_element(),
        ),
    )]
}

/// Automation: letting the bay command control Bay, installing it, and the way to the coding agents.
pub(super) fn automation(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (install, title, installing) = crate::cli::install_row(cx);
    let control = crate::cli::control_description(cx);
    vec![
        section_header(roles, "Automation", None),
        group(
            roles,
            vec![
                setting_toggle(
                    &view.host,
                    roles,
                    "cliControl",
                    Setting::CliControl,
                    Some(&control),
                    cx,
                ),
                setting_toggle(
                    &view.host,
                    roles,
                    "showControlPill",
                    Setting::ShowControlPill,
                    Some(
                        "A pill at the bottom of the window names what’s in control and can stop it.",
                    ),
                    cx,
                ),
                row(
                    roles,
                    Setting::InstallCli,
                    Some(&install),
                    Some(kit::action(
                        "apps-install-cli",
                        title,
                        kit::Kind::Normal,
                        !installing,
                        roles,
                        |_, _, cx| crate::cli::install(cx),
                    )),
                ),
                page_row(
                    roles,
                    "codingAgents",
                    Some("Agents that use your web page tabs over MCP."),
                    view.host.page_value("codingAgents", cx),
                    cx,
                ),
            ],
        ),
    ]
}
