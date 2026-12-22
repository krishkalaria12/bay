//! Command-bar access to the current page's Chromium actions, including unpinned buttons.
use super::{activate, anchor, engine, model, state};
use bay_runtime::bar_actions::{BarAction, addons};
use bay_runtime::extensions::ActionState;
use gpui::App;
use std::collections::HashMap;

pub fn revision(cx: &App) -> u64 {
    state(cx).map_or(0, |s| s.action_revision)
}

pub(super) fn states(browser_id: i64, ids: &[String]) -> Option<HashMap<String, ActionState>> {
    if browser_id == 0 || ids.is_empty() {
        return None;
    }
    let answer = serde_json::from_str(&engine::action_states(browser_id, ids)?).ok()?;
    Some(model::parse_action_states(&answer))
}

/// Read once per palette revision. Recheck a single action immediately before dispatch.
fn available(window: &str, only: Option<&str>, cx: &App) -> Vec<(BarAction, ActionState)> {
    let Some(s) = state(cx) else {
        return Vec::new();
    };
    let b = s.host.store(cx);
    let Some(tab) = b.active_tab_id(window, None) else {
        return Vec::new();
    };
    let shown = model::window_extensions(&s.lists, b, window);
    let ids: Vec<_> = shown
        .iter()
        .filter(|ext| ext.has_action != Some(false) && only.is_none_or(|id| ext.id == id))
        .map(|ext| ext.id.clone())
        .collect();
    let Some(mut states) = states(s.host.browser_id(&tab, cx), &ids) else {
        return Vec::new();
    };
    shown
        .into_iter()
        .filter_map(|ext| {
            let state = states.remove(&ext.id)?;
            Some((addons::extension(ext, &state)?, state))
        })
        .collect()
}

pub fn actions(window: &str, cx: &App) -> Vec<BarAction> {
    available(window, None, cx)
        .into_iter()
        .map(|(action, _)| action)
        .collect()
}

pub fn press(window: &str, id: &str, cx: &mut App) -> bool {
    let Some((_, tab_state)) = available(window, Some(id), cx)
        .into_iter()
        .find(|(row, _)| row.id.strip_prefix(addons::EXTENSION) == Some(id))
    else {
        return false;
    };
    activate(window, id, anchor(window, id), Some(tab_state), cx);
    true
}
