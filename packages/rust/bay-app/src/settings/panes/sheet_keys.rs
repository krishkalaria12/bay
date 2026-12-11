//! The Return and Escape handlers explicitly wired by Settings' TextFields.

use bay_widgets::text_input::TextInput;
use gpui::{App, Context, Entity, Focusable, KeyDownEvent, Window};

use super::data::Sheet;
use super::{autofill, links, live_folders, privacy};
use crate::settings::SettingsWindow;

fn focused(field: &Entity<TextInput>, window: &Window, cx: &App) -> bool {
    field.focus_handle(cx).is_focused(window)
}

pub fn on_key(
    view: &mut SettingsWindow,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    let enter = event.keystroke.key == "enter";
    let escape = event.keystroke.key == "escape";
    if !enter && !escape {
        return;
    }
    let engine = view.engine_sheet.as_ref().is_some_and(|sheet| {
        [&sheet.name, &sheet.keyword, &sheet.url]
            .iter()
            .any(|f| focused(f, window, cx))
    });
    let rule = view.pane_state.rule_sheet.as_ref().is_some_and(|sheet| {
        [&sheet.pattern, &sheet.source_app]
            .iter()
            .any(|f| focused(f, window, cx))
    });
    let privacy = privacy::keyboard_field(view, window, cx);
    let handled = if engine {
        if enter {
            view.save_engine(cx);
        } else {
            view.engine_sheet = None;
        }
        true
    } else if rule {
        if enter {
            links::save_rule(view, cx);
        } else {
            view.pane_state.rule_sheet = None;
        }
        true
    } else if privacy {
        if escape {
            view.data.sheet = None;
        } else if matches!(view.data.sheet, Some(Sheet::AddList(_))) {
            privacy::add_list(view, cx);
        } else {
            privacy::use_dns(view, cx);
        }
        true
    } else if enter && autofill::keyboard_field(view, window, cx) {
        autofill::save_address(view, cx);
        true
    } else if enter {
        let live = view.pane_state.live_sheet.as_ref().is_some_and(|sheet| {
            let index = match sheet.source.as_str() {
                "github" | "notion" => 0,
                "gitlab" | "bitbucket" => 1,
                "confluence" => 2,
                _ => return false,
            };
            !sheet.busy
                && sheet.fields.get(index).is_some_and(|f| {
                    focused(f, window, cx)
                        && (sheet.source != "github" || !f.read(cx).text().is_empty())
                })
        });
        if live {
            live_folders::connect(view, cx);
        }
        live
    } else {
        false
    };
    if handled {
        cx.stop_propagation();
        cx.notify();
    }
}
