//! ↩ and Escape over Settings' sheets (TextField's onSubmit and onEscape): ↩ does what the sheet's default button
//! does, and Escape closes the sheets whose fields close them.

use gpui::{Context, KeyDownEvent};

use super::data::Sheet;
use super::{autofill, links, live_folders, passwords, plugins, privacy};
use crate::settings::SettingsWindow;

/// A key the focused field left: ↩ or Escape for the sheet in front.
pub fn on_key(view: &mut SettingsWindow, event: &KeyDownEvent, cx: &mut Context<SettingsWindow>) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    let handled = match event.keystroke.key.as_str() {
        "enter" => submit(view, cx),
        "escape" => escape(view, cx),
        _ => false,
    };
    if handled {
        cx.stop_propagation();
        cx.notify();
    }
}

/// Runs the sheet's default button; false when no sheet takes ↩.
fn submit(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> bool {
    if view.engine_sheet.is_some() {
        view.save_engine(cx);
        return true;
    }
    match view.data.sheet {
        Some(Sheet::AddList(_)) => {
            privacy::add_list(view, cx);
            return true;
        }
        Some(Sheet::DnsTemplate(_)) => {
            privacy::use_dns(view, cx);
            return true;
        }
        Some(Sheet::Address(_)) => {
            autofill::save_address(view, cx);
            return true;
        }
        Some(Sheet::Card(_)) => {
            autofill::save_card(view, cx);
            return true;
        }
        Some(Sheet::Password(_)) => {
            passwords::submit(view, cx);
            return true;
        }
        Some(Sheet::FilterLists | Sheet::Site(_) | Sheet::WhatsSent) => {
            view.data.sheet = None;
            return true;
        }
        Some(Sheet::MyFilters(_)) => return false,
        None => {}
    }
    if view.pane_state.plugin_sheet.is_some() {
        plugins::close_sheet(view, cx);
        return true;
    }
    if view.pane_state.engine_differences {
        view.pane_state.engine_differences = false;
        return true;
    }
    if view.pane_state.rule_sheet.is_some() {
        links::save_rule(view, cx);
        return true;
    }
    if let Some(sheet) = view.pane_state.live_sheet.as_ref() {
        // Google's sheet signs in by its button; the others connect with what's typed.
        let typed = sheet
            .fields
            .first()
            .is_some_and(|f| !f.read(cx).text().trim().is_empty());
        if sheet.source != "google" && !sheet.busy && typed {
            live_folders::connect(view, cx);
        }
        return true;
    }
    false
}

/// Closes a sheet whose fields close it on Escape.
fn escape(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> bool {
    if view.engine_sheet.take().is_some() || view.pane_state.rule_sheet.take().is_some() {
        return true;
    }
    if matches!(view.data.sheet, Some(Sheet::Password(_))) {
        passwords::escape(view, cx);
        return true;
    }
    if view.data.sheet.take().is_some() {
        return true;
    }
    std::mem::take(&mut view.pane_state.engine_differences)
}
