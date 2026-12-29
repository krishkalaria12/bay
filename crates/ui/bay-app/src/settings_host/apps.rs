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
    let rows = vec![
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
                    Some("A pill at the bottom of the window names it and can stop it."),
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
                    Some("Agents you let use your pages."),
                    view.host.page_value("codingAgents", cx),
                    cx,
                ),
            ],
        ),
    ];
    #[cfg(target_os = "macos")]
    let rows = automation_clients(rows, roles, cx);
    rows
}

#[cfg(target_os = "macos")]
fn automation_clients(mut rows: Vec<AnyElement>, roles: &Roles, cx: &gpui::App) -> Vec<AnyElement> {
    use bay_runtime::control::approval::Access;
    let Some(approvals) = crate::cli::approvals(cx) else {
        return rows;
    };
    const PAIR: &str = "bay pair";
    rows.push(section_header(roles, "Terminal clients", Some(
        "Run this to open a paired shell. Approve only the matching code. Programs started from that shell can use its access until you turn off control or quit Bay."
    )));
    let mut clients = vec![row(
        roles,
        PAIR,
        None,
        Some(kit::action(
            "cli-copy-pair",
            "Copy",
            kit::Kind::Normal,
            true,
            roles,
            |_, _, cx| bay_widgets::copy_text(PAIR, cx),
        )),
    )];
    for key in approvals.waiting(std::time::Instant::now()) {
        let code = key.code();
        let mut buttons = div().flex().items_center().gap(px(space::SMALL));
        for (label, access) in [
            ("Deny", None),
            ("Read", Some(Access::Read)),
            ("Control", Some(Access::Control)),
        ] {
            buttons = buttons.child(
                kit::button(
                    gpui::SharedString::from(format!("pair-{code}-{label}")),
                    label,
                    kit::Kind::Normal,
                    true,
                    roles,
                )
                .on_click(move |_, _, cx| crate::cli::decide_access(key, access, cx)),
            );
        }
        clients.push(row(roles, &code, Some("Read includes tabs, history and events. Control also allows changes, plugins and access to signed-in pages through DevTools."), Some(buttons.into_any_element())));
    }
    for (key, access) in approvals.approved() {
        clients.push(row(
            roles,
            key.code(),
            Some(match access {
                Access::Read => "Read only",
                Access::Control => "Control. Removing this key disconnects all DevTools sessions.",
            }),
            Some(kit::remove_button(
                format!("revoke-{}", key.code()),
                "Revoke access",
                roles,
                move |_, _, cx| crate::cli::revoke_access(key, cx),
            )),
        ));
    }
    rows.push(group(roles, clients));
    rows
}
