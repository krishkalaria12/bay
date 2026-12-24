//! Settings › Advanced › Coding agents (components/settings/panes/CodingAgents.tsx): the agents with their own access,
//! where they reach, and the ones still waiting for an answer; the sheet that picks an agent's spaces.

use crate::settings::SettingsWindow;
use bay_runtime::cli::agents;
use bay_settings::controls::{group, row, text_in};
use bay_settings::kit;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::ui::Checkbox;
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};

fn buttons(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .children(children)
        .into_any_element()
}

/// The group (CodingAgents): nothing when no agent has access or is waiting.
pub(super) fn coding_agents(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let found = crate::cli::agents(cx);
    if found.agents.is_empty() && found.requests.is_empty() {
        return None;
    }
    let b = view.host.store(cx);
    let mut rows = Vec::new();
    for request in &found.requests {
        let (refuse, allow) = (request.agent.clone(), request.agent.clone());
        rows.push(row(
            roles,
            &request.name,
            Some("Asked to use Bay and is waiting for your answer."),
            Some(buttons(vec![
                kit::button(
                    SharedString::from(format!("agent-refuse-{refuse}")),
                    "Don't Allow",
                    kit::Kind::Normal,
                    true,
                    roles,
                )
                .on_click(move |_, _, cx| crate::cli::refuse_agent(&refuse, cx))
                .into_any_element(),
                kit::button(
                    SharedString::from(format!("agent-allow-{allow}")),
                    "Allow…",
                    kit::Kind::Main,
                    true,
                    roles,
                )
                .on_click(move |_, _, cx| crate::cli::open_sheet(&allow, cx))
                .into_any_element(),
            ])),
        ));
    }
    for agent in &found.agents {
        let (spaces, remove) = (agent.id.clone(), agent.id.clone());
        rows.push(row(
            roles,
            &agent.name,
            Some(&agents::reach(b, agent)),
            Some(buttons(vec![
                kit::button(
                    SharedString::from(format!("agent-spaces-{spaces}")),
                    "Spaces…",
                    kit::Kind::Normal,
                    true,
                    roles,
                )
                .on_click(move |_, _, cx| crate::cli::open_sheet(&spaces, cx))
                .into_any_element(),
                kit::button(
                    SharedString::from(format!("agent-remove-{remove}")),
                    "Remove",
                    kit::Kind::Destructive,
                    true,
                    roles,
                )
                .on_click(move |_, _, cx| crate::cli::remove_agent(&remove, cx))
                .into_any_element(),
            ])),
        ));
    }
    Some(group(roles, rows))
}

/// A checkbox with its label; a turned-off one doesn't change.
fn check(
    id: String,
    label: &str,
    on: bool,
    disabled: bool,
    roles: &Roles,
    pressed: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .child(
            Checkbox::new(SharedString::from(id), label.to_owned(), on, roles)
                .disabled(disabled)
                .on_click(move |_, _, cx| pressed(cx)),
        )
        .into_any_element()
}

/// Spaces {name} Can Use (SpacesSheet): every space (with ones made later), or the ones ticked.
pub(super) fn spaces_sheet(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = crate::cli::sheet(cx)?;
    let spaces = agents::spaces(view.host.store(cx));
    let mut body = vec![
        kit::sheet_title(format!("Spaces {} Can Use", sheet.name)),
        text_in(TextRole::Support, roles.text_second)
            .mt(px(space::TIGHT))
            .mb(px(space::ROW))
            .child("It can open, read and use web pages in these spaces. Private windows are never reachable.")
            .into_any_element(),
        check(
            "agent-sheet-every".to_owned(),
            "Every space, including new ones",
            sheet.every,
            false,
            roles,
            move |cx| crate::cli::edit_sheet(cx, |s| s.every = !s.every),
        ),
    ];
    for (id, name) in spaces {
        let ticked = sheet.ticked.contains(&id);
        body.push(
            div()
                .mt(px(space::SMALL))
                .ml(px(space::GROUP))
                .child(check(
                    format!("agent-sheet-{id}"),
                    &name,
                    sheet.every || ticked,
                    sheet.every,
                    roles,
                    move |cx| {
                        let id = id.clone();
                        crate::cli::edit_sheet(cx, move |s| {
                            if ticked {
                                s.ticked.retain(|t| *t != id);
                            } else {
                                s.ticked.push(id);
                            }
                        })
                    },
                ))
                .into_any_element(),
        );
    }
    let ready = sheet.every || !sheet.ticked.is_empty();
    body.push(kit::buttons(
        Vec::new(),
        vec![
            kit::sheet_action(
                "agent-sheet-cancel",
                "Cancel",
                kit::Kind::Normal,
                true,
                roles,
                |_, _, cx| crate::cli::set_sheet(None, cx),
            ),
            kit::sheet_action(
                "agent-sheet-allow",
                "Allow",
                kit::Kind::Main,
                ready,
                roles,
                |_, _, cx| crate::cli::save_sheet(cx),
            ),
        ],
    ));
    Some(kit::sheet(
        "agent-spaces-sheet",
        420.,
        roles,
        body,
        |_, cx| crate::cli::set_sheet(None, cx),
        cx,
    ))
}
