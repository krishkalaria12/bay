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
        if !b.tabs.get(&tab).is_some_and(|t| t.space_id != space)
            || !b.spaces.contains_key(&space)
            || b.windows.get(&window).is_none_or(|w| w.incognito)
        { return; }
        let warn = warn_before_space_move(b);
        let target_window = window.clone();
        let run = move |confirmed, suppressed, cx: &mut App| {
            super::change_store(cx, move |b| {
                if suppressed { b.update_settings([("warnBeforeMovingTabsToSpace".into(), json!(false))]); }
                if confirmed { b.move_tab_to_space(&tab, &space, Some(&target_window)); }
            });
        };
        if !warn { return run(true, false, cx) }
        let mut options = super::ConfirmOptions::new(
            "Move Tab to Space?",
            "Each space has separate logins and site data. The tab will reload using the destination space's data.",
            "Move Tab",
        ).within(&window);
        options.suppression = Some("Don't warn me again".into());
        super::confirm(options, cx, run);
    });
}
