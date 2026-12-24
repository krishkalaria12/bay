//! The Return and Escape handlers explicitly wired by Settings' TextFields.

use super::data::Sheet;
use super::{autofill, links, privacy};
use crate::SettingsWindow;
use bay_widgets::text_input::TextInput;
use gpui::{App, Context, Entity, Focusable, KeyDownEvent, Window};

fn focused(field: &Entity<TextInput>, window: &Window, cx: &App) -> bool {
    field.focus_handle(cx).is_focused(window)
}

/// Escape is a sheet's Cancel, wherever the focus is. My Filters stays: a page of rules is too much to lose to one key.
fn close(view: &mut SettingsWindow) -> bool {
    if let Some(Sheet::Password(sheet)) = &mut view.data.sheet
        && sheet.editing.take().is_some()
    {
        return true;
    }
    let differences = std::mem::take(&mut view.pane_state.engine_differences);
    let sheet = view
        .data
        .sheet
        .take_if(|sheet| !matches!(sheet, Sheet::MyFilters(_)));
    view.engine_sheet.take().is_some()
        || view.pane_state.rule_sheet.take().is_some()
        || sheet.is_some()
        || differences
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
    let handled = if escape && close(view) {
        true
    } else if enter && engine {
        view.save_engine(cx);
        true
    } else if enter && rule {
        links::save_rule(view, cx);
        true
    } else if enter && privacy {
        if matches!(view.data.sheet, Some(Sheet::AddList(_))) {
            privacy::add_list(view, cx);
        } else {
            privacy::use_dns(view, cx);
        }
        true
    } else if enter && autofill::keyboard_field(view, window, cx) {
        autofill::save_address(view, cx);
        true
    } else {
        view.host.clone().sheet_key(view, event, window, cx)
    };
    if handled {
        cx.stop_propagation();
        cx.notify();
    }
}
