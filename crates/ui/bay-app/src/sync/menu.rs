//! Other devices' recent tabs in the sidebar. Rebuild choices when the native menu returns.
use bay_command_bar::{CommandBarHost, handoff_actions};
use bay_core::sync::tab_search::grouped_tabs;
use bay_host::{HostExt, Toast};
use bay_runtime::command_bar::{Disposition, handoff::Handoff};
use bay_runtime::settings_panes::sync::ago;
use bay_state::store::is_incognito_space;
use bay_sync_engine::{RemoteTabs, SyncStatus, SyncUi};
use bay_widgets::MenuItem;
use gpui::{App, Entity};

use crate::app::Shell;
use crate::host::ShellHost;

pub(crate) fn available<'a>(sync: &'a SyncUi, space: &str) -> Option<(&'a [RemoteTabs], &'a str)> {
    let link = sync.profiles.get(space)?;
    if !sync.enabled
        || !sync.types.tabs
        || is_incognito_space(space)
        || matches!(
            sync.status,
            SyncStatus::Off | SyncStatus::Locked | SyncStatus::Reset | SyncStatus::Unavailable
        )
        || !link.enabled
        || link.retire == Some(true)
        || link.sync_id.is_empty()
    {
        return None;
    }
    Some((
        sync.remote_tabs.get(space).map_or(&[], Vec::as_slice),
        &link.sync_id,
    ))
}

pub fn for_window(shell: &Entity<Shell>, window_id: &str, cx: &App) -> Option<MenuItem> {
    let current = shell.read(cx);
    let b = &current.store;
    let w = b.windows.get(window_id)?;
    if w.incognito || is_incognito_space(&w.space_id) {
        return None;
    }
    let sync = super::ui();
    if sync.status == SyncStatus::Locked {
        return Some(
            MenuItem::action("synced-locked", "Unlock Sync to see other devices").enabled(false),
        );
    }
    let (devices, sync_id) = available(&sync, &w.space_id)?;
    let now = b.now();
    let mut groups = Vec::new();
    let offline = sync.status == SyncStatus::Offline;
    for device in devices {
        let mut pages = grouped_tabs(
            std::slice::from_ref(device),
            now as i64,
            current.reading.enabled(),
        );
        pages.sort_by_key(|page| std::cmp::Reverse(page.sources[0].active_ms));
        let children: Vec<_> = pages
            .iter()
            .filter_map(|page| {
                let handoff = Handoff::new(b, window_id, &w.space_id, sync_id, &page.sources[0])?;
                Some(MenuItem::submenu(&page.title, handoff_actions(&handoff)))
            })
            .collect();
        if !children.is_empty() {
            let status = if offline { "Offline · " } else { "" };
            let name = format!(
                "{status}{} · {}",
                device.name,
                ago(device.last_seen_ms as f64, now)
            );
            groups.push(MenuItem::submenu(name, children).symbol("laptopcomputer"));
        }
    }
    if groups.is_empty() {
        groups.push(
            MenuItem::action(
                "synced-empty",
                "Open a tab in this Space on another synced device",
            )
            .enabled(false),
        );
    }
    Some(MenuItem::submenu("All devices", groups).symbol("macbook.and.iphone"))
}

pub fn open(shell: &Entity<Shell>, window_id: &str, choice: &str, cx: &mut App) -> bool {
    if !choice.starts_with("synced:") {
        return false;
    }
    let host = ShellHost(shell.clone());
    let sync = super::ui();
    let opened = {
        let current = shell.read(cx);
        let reading = current.reading.enabled();
        let now = current.store.now() as i64;
        let space = current
            .store
            .windows
            .get(window_id)
            .map(|w| w.space_id.clone());
        space.and_then(|space| {
            let (devices, sync_id) = available(&sync, &space)?;
            grouped_tabs(devices, now, reading)
                .iter()
                .flat_map(|tab| &tab.sources)
                .find_map(|source| {
                    let handoff =
                        Handoff::new(&shell.read(cx).store, window_id, &space, sync_id, source)?;
                    handoff.resolve(choice)?;
                    host.edit(cx, |b| {
                        handoff.open(b, window_id, choice, Disposition::NewTab, false)
                    })
                })
        })
    };
    if let Some((tab, outcome)) = opened {
        host.synced_tab_opened(&tab, outcome, cx);
    } else {
        let title = if sync.status == SyncStatus::Locked {
            "Unlock Sync to see other devices"
        } else {
            "This tab or device is no longer available in this Space."
        };
        crate::toast::show(cx, window_id, Toast::plain(title));
    }
    true
}
