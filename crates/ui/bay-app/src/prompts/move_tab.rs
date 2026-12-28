//! Move Tab to Space's warning, shared by commands and row menus.

use gpui::App;
use serde_json::json;

pub fn warn_before_space_move(b: &bay_state::Browser) -> bool {
    b.settings
        .value("warnBeforeMovingTabsToSpace")
        .and_then(|v| v.as_bool())
        == Some(true)
}

/// Asks after the current store update, then moves with the destination's site data.
pub fn move_tab_to_space(tab: &str, space: &str, window: &str, cx: &mut App) {
    let (tab, space, window) = (tab.to_owned(), space.to_owned(), window.to_owned());
    cx.defer(move |cx| {
        let Some(shell) = super::shell_of(cx) else { return };
        let b = &shell.read(cx).store;
        let Some(source) = b.tabs.get(&tab).map(|t| t.space_id.clone()) else { return };
        if source == space || bay_state::store::is_incognito_space(&source)
            || b.windows.get(&window).is_none_or(|w| w.incognito)
        { return; }
        if space == "new" {
            return crate::space_panel_host::open_for_tab(&shell, &window, tab, cx);
        }
        if !b.spaces.contains_key(&space) { return; }
        let warn = warn_before_space_move(b);
        let target_window = window.clone();
        let run = move |confirmed, suppressed, cx: &mut App| {
            super::change_store(cx, move |b| {
                if b.tabs.get(&tab).is_none_or(|t| t.space_id != source)
                    || !b.spaces.contains_key(&space)
                    || b.windows.get(&target_window).is_none_or(|w| w.incognito)
                { return; }
                if suppressed { b.update_settings([("warnBeforeMovingTabsToSpace".into(), json!(false))]); }
                if confirmed {
                    b.move_tab_to_space(&tab, &space, Some(&target_window));
                    crate::telemetry::record("browser_action", json!({"action":"space_move"}));
                }
            });
        };
        if !warn { return run(true, false, cx) }
        let options = super::ConfirmOptions::new(
            "Move tab to another space?",
            "Each space has separate sign-ins and site data. The tab will reload using the destination space’s data.",
            "Move Tab",
        )
        .always("Always Move Tabs")
        .within(&window);
        super::confirm(options, cx, run);
    });
}
