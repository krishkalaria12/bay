//! Settings › Advanced › Coding agents (components/settings/panes/CodingAgents.tsx): the agents with their own access,
//! where they reach, and the ones still waiting for an answer; the sheet that picks an agent's spaces.

use bay_runtime::cli::agents;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::color;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use super::parts::{self, push_button};
use crate::settings::SettingsWindow;
use crate::settings::controls::push_button as button;
use crate::settings::controls::{group, row};

fn buttons(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .children(children)
        .into_any_element()
}

/// The group (CodingAgents): nothing when no agent has access or is waiting.
pub(super) fn coding_agents(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let found = crate::cli::agents(cx);
    if found.agents.is_empty() && found.requests.is_empty() {
        return None;
    }
    let b = &view.shell.read(cx).store;
    let destructive = form_colors(theme.dark).destructive;
    let mut rows = Vec::new();
    for request in &found.requests {
        let (refuse, allow) = (request.agent.clone(), request.agent.clone());
        rows.push(row(
            theme,
            &request.name,
            Some("Asked to use Bay and is waiting for your answer."),
            Some(buttons(vec![
                button(
                    SharedString::from(format!("agent-refuse-{refuse}")),
                    "Don't Allow",
                    false,
                    theme,
                )
                .on_click(move |_, _, cx| crate::cli::refuse_agent(&refuse, cx))
                .into_any_element(),
                button(
                    SharedString::from(format!("agent-allow-{allow}")),
                    "Allow…",
                    true,
                    theme,
                )
                .on_click(move |_, _, cx| crate::cli::open_sheet(&allow, cx))
                .into_any_element(),
            ])),
        ));
    }
    for agent in &found.agents {
        let (spaces, remove) = (agent.id.clone(), agent.id.clone());
        rows.push(row(
            theme,
            &agent.name,
            Some(&agents::reach(b, agent)),
            Some(buttons(vec![
                button(
                    SharedString::from(format!("agent-spaces-{spaces}")),
                    "Spaces…",
                    false,
                    theme,
                )
                .on_click(move |_, _, cx| crate::cli::open_sheet(&spaces, cx))
                .into_any_element(),
                button(
                    SharedString::from(format!("agent-remove-{remove}")),
                    "Remove",
                    false,
                    theme,
                )
                .text_color(color(destructive))
                .on_click(move |_, _, cx| crate::cli::remove_agent(&remove, cx))
                .into_any_element(),
            ])),
        ));
    }
    Some(group(theme, rows))
}

/// A checkbox with its label; a turned-off one doesn't change.
fn check(
    id: String,
    label: &str,
    on: bool,
    disabled: bool,
    theme: &Theme,
    pressed: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id.clone()))
        .role(gpui::Role::CheckBox)
        .aria_label(SharedString::from(label.to_owned()))
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .aria_disabled(disabled)
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(px(13.))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.focusable()
                .tab_stop(true)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
                .on_click(move |_, _, cx| pressed(cx))
        })
        .child(crate::pages::checkbox_mark(
            SharedString::from(format!("{id}-box")),
            on,
            theme,
        ))
        .child(SharedString::from(label.to_owned()))
        .into_any_element()
}

/// Spaces {name} Can Use (SpacesSheet): every space (with ones made later), or the ones ticked.
pub(super) fn spaces_sheet(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = crate::cli::sheet(cx)?;
    let spaces = agents::spaces(&view.shell.read(cx).store);
    let mut body = vec![
        parts::sheet_title(format!("Spaces {} Can Use", sheet.name)),
        div()
            .mt(px(4.))
            .mb(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(color(&theme.text_secondary))
            .child("It can open, read and use web pages in these spaces. Private windows are never reachable.")
            .into_any_element(),
        check(
            "agent-sheet-every".to_owned(),
            "Every space, including new ones",
            sheet.every,
            false,
            theme,
            move |cx| crate::cli::edit_sheet(cx, |s| s.every = !s.every),
        ),
    ];
    for (id, name) in spaces {
        let ticked = sheet.ticked.contains(&id);
        body.push(
            div()
                .mt(px(6.))
                .ml(px(18.))
                .child(check(
                    format!("agent-sheet-{id}"),
                    &name,
                    sheet.every || ticked,
                    sheet.every,
                    theme,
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
    body.push(
        div()
            .mt(px(18.))
            .flex()
            .gap(px(8.))
            .child(div().flex_1())
            .child(push_button(
                "agent-sheet-cancel",
                "Cancel",
                false,
                false,
                theme,
                |_, cx| crate::cli::set_sheet(None, cx),
            ))
            .child(push_button(
                "agent-sheet-allow",
                "Allow",
                true,
                !ready,
                theme,
                |_, cx| crate::cli::save_sheet(cx),
            ))
            .into_any_element(),
    );
    Some(parts::sheet(
        "agent-spaces-sheet",
        420.,
        theme,
        body,
        |_, cx| crate::cli::set_sheet(None, cx),
        cx,
    ))
}
