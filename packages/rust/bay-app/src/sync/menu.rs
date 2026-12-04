//! Other devices' recent tabs in the sidebar's menu (sync/menu.ts).

use bay_state::store::NewTab;
use bay_widgets::MenuItem;
use gpui::{App, Entity};

use crate::app::{Shell, update_store};

fn item(line: bay_sync_engine::ui::MenuLine) -> MenuItem {
    MenuItem {
        id: Some(line.id),
        title: line.title,
        enabled: line.enabled,
        symbol: line.symbol.map(str::to_owned),
        children: (!line.children.is_empty())
            .then(|| line.children.into_iter().map(item).collect()),
        ..MenuItem::default()
    }
}

pub fn for_window(shell: &Entity<Shell>, window_id: &str, cx: &App) -> Option<MenuItem> {
    let space = &shell.read(cx).store.windows.get(window_id)?.space_id;
    let state = super::ui();
    bay_sync_engine::ui::synced_devices_menu(state.remote_tabs.get(space)?).map(item)
}

pub fn open(shell: &Entity<Shell>, window_id: &str, choice: &str, cx: &mut App) -> bool {
    if !choice.starts_with("synced:") {
        return false;
    }
    let url = shell
        .read(cx)
        .store
        .windows
        .get(window_id)
        .and_then(|window| {
            let state = super::ui();
            bay_sync_engine::ui::synced_tab_url(choice, state.remote_tabs.get(&window.space_id)?)
        });
    if let Some(url) = url {
        update_store(shell, cx, |browser| {
            browser.new_tab(
                window_id,
                NewTab {
                    url: Some(url),
                    ..NewTab::default()
                },
            );
        });
    }
    true
}
