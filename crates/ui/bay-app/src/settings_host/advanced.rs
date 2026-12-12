//! Settings › Advanced's Websites and Terminal sections (components/settings/panes/Advanced.tsx BoostsRow and the
//! terminal rows): every Boost on or off, and the bay command's install and control.

use bay_runtime::boosts_doc;
use bay_theme::Theme;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, px,
};

use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, setting_toggle, toggle};
use crate::settings::kit::push_button;

/// Websites: the Boosts row (BoostsRow), with Show Boosts and the switch.
pub(super) fn websites(theme: &Theme, cx: &mut Context<SettingsWindow>) -> Vec<AnyElement> {
    crate::library::start(cx);
    let (on, count) = crate::library::state(cx)
        .map(|s| (s.boosts.on(), s.boosts.rows().len()))
        .unwrap_or((true, 0));
    let show = push_button(
        "advanced-boosts",
        "Show Boosts",
        false,
        false,
        theme,
        move |_, cx| {
            crate::library::open_library_page(
                &crate::library_host::host(&super::shell(cx)),
                None,
                Some("boosts"),
                cx,
            )
        },
    );
    let switch = toggle("setting-boosts", on, false, theme)
        .aria_label("Boosts")
        .on_click(move |_, _, cx| {
            crate::library::change_boosts(cx, |d| {
                d.set_on(!on);
                true
            });
        })
        .into_any_element();
    vec![
        section_header(theme, "Websites", None),
        group(
            theme,
            vec![row(
                theme,
                "Boosts",
                Some(&boosts_doc::description(count)),
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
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
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let (install, title, installing) = crate::cli::install_row(cx);
    let control = crate::cli::control_description(cx);
    let mut out = vec![
        section_header(theme, "Terminal", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Install the bay command",
                    Some(&install),
                    Some(push_button(
                        "advanced-install-cli",
                        title,
                        false,
                        installing,
                        theme,
                        |_, cx| crate::cli::install(cx),
                    )),
                ),
                setting_toggle(
                    &view.host,
                    theme,
                    "cliControl",
                    "Let the bay command control Bay",
                    Some(&control),
                    cx,
                ),
                row(
                    theme,
                    "Coding agents (MCP)",
                    Some(
                        "Coding agents can list, read and use your web page tabs over MCP while the control above is on, never private windows. In a terminal: bay mcp install --agent claude-code (or codex, cursor, vscode). Bay asks the first time an agent connects, and lets it use only the spaces you allow.",
                    ),
                    None,
                ),
            ],
        ),
    ];
    out.extend(super::coding_agents::coding_agents(view, theme, cx));
    out
}
