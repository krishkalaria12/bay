//! Settings › Advanced's Websites and Terminal sections (components/settings/panes/Advanced.tsx BoostsRow and the
//! terminal rows): every Boost on or off, and the bay command's install and control.

use crate::settings::SettingsWindow;
use bay_runtime::boosts_doc;
use bay_runtime::settings_nav::Setting;
use bay_settings::controls::{group, row, section_header, setting_toggle};
use bay_settings::kit::{self};
use bay_theme::design::{Roles, space};
use bay_widgets::ui::Switch;
use gpui::{AnyElement, Context, div, prelude::*, px};

/// Websites: the Boosts row (BoostsRow), with Show Boosts and the switch.
pub(super) fn websites(roles: &Roles, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    crate::library::start(cx);
    let (on, count) = crate::library::state(cx)
        .map(|s| (s.boosts.on(), s.boosts.rows().len()))
        .unwrap_or((true, 0));
    let show = kit::action(
        "advanced-boosts",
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
    vec![
        section_header(roles, "Websites", None),
        group(
            roles,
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
            )],
        ),
    ]
}

/// Terminal: installing the bay command, letting it control Bay, coding agents over MCP, and the agents' access.
pub(super) fn terminal(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (install, title, installing) = crate::cli::install_row(cx);
    let control = crate::cli::control_description(cx);
    let mut out = vec![
        section_header(roles, "Terminal", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    Setting::InstallCli,
                    Some(&install),
                    Some(kit::action(
                        "advanced-install-cli",
                        title,
                        kit::Kind::Normal,
                        !installing,
                        roles,
                        |_, _, cx| crate::cli::install(cx),
                    )),
                ),
                setting_toggle(
                    &view.host,
                    roles,
                    "cliControl",
                    Setting::CliControl,
                    Some(&control),
                    cx,
                ),
                row(
                    roles,
                    Setting::McpAgents,
                    Some(
                        "Coding agents can list, read and use your web page tabs over MCP while the control above is on, never private windows. In a terminal: bay mcp install --agent claude-code (or codex, cursor, vscode). Bay asks the first time an agent connects, and lets it use only the spaces you allow.",
                    ),
                    None,
                ),
            ],
        ),
    ];
    out.extend(super::coding_agents::coding_agents(view, roles, cx));
    out
}
