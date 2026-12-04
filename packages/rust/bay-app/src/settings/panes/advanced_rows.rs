//! Settings › Advanced's Websites and Terminal sections (components/settings/panes/Advanced.tsx BoostsRow and the
//! terminal rows): every Boost on or off, and the bay command's install and control.

use bay_runtime::boosts_doc::{self, BOOSTS_DOC};
use bay_theme::Theme;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, px,
};

use super::parts::push_button;
use crate::app::update_store;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, setting_toggle, toggle};

fn data() -> Option<bay_state::DataDir> {
    std::env::var_os("BAY_DATA_DIR").map(bay_state::DataDir::new)
}

/// Websites: the Boosts row (BoostsRow), with Show Boosts and the switch.
pub(super) fn websites(view: &SettingsWindow, theme: &Theme) -> Vec<AnyElement> {
    let doc = data().and_then(|d| d.read(BOOSTS_DOC).ok().flatten());
    let (on, count) = boosts_doc::state(doc.as_deref());
    let shell = view.shell.clone();
    let show = push_button(
        "advanced-boosts",
        "Show Boosts",
        false,
        false,
        theme,
        move |_, cx| {
            update_store(&shell, cx, |b| {
                if let Some(w) = b.resolve_window_id(None) {
                    crate::commands::open_internal_page(b, &w, "library");
                }
            })
        },
    );
    let switch = toggle("setting-boosts", on, false, theme)
        .on_click(move |_, _, cx| {
            let Some(dir) = data() else { return };
            let doc = dir.read(BOOSTS_DOC).ok().flatten();
            // An unreadable file is kept as it is, not overwritten.
            if let Some(next) = boosts_doc::with_on(doc.as_deref(), !on)
                && let Err(error) = dir.write(BOOSTS_DOC, &next)
            {
                eprintln!("bay: boosts.json couldn't be saved: {error}");
            }
            cx.refresh_windows();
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
                    &view.shell,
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
