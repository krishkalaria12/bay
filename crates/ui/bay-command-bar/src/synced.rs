//! Synced tabs use the normal result list, keyboard navigation and platform menu. All filtering is local.
use bay_core::input::suggest::{Suggestion, display_url};
use bay_core::sync::tab_search::SyncedTabMatch;
use bay_host::HostExt;
use bay_host::Toast;
use bay_runtime::command_bar::handoff::Handoff;
use bay_runtime::settings_panes::sync::ago;
use bay_widgets::MenuItem;
use gpui::{App, Context, Window};

use super::{CommandBar, Disposition};

/// Capture the profile alongside the result so relinking invalidates visible rows.
pub struct LinkedTab {
    pub sync_id: String,
    pub page: SyncedTabMatch,
}

impl LinkedTab {
    pub fn bind(pages: Vec<SyncedTabMatch>, sync_id: &str) -> Vec<Self> {
        pages
            .into_iter()
            .map(|page| Self {
                sync_id: sync_id.to_owned(),
                page,
            })
            .collect()
    }
}

/// Both the sidebar and the command bar present the same local and remote choices.
pub fn handoff_actions(handoff: &Handoff<'_>) -> Vec<MenuItem> {
    let mut actions = Vec::new();
    let title = if handoff.local_id.is_some() {
        actions.push(
            MenuItem::action(handoff.id("switch"), "Switch to local tab").symbol("arrow.right"),
        );
        "Open a copy from start"
    } else {
        "Open from start"
    };
    actions.push(MenuItem::action(handoff.id("start"), title).symbol("plus.square.on.square"));
    if handoff.source.percent > 0 {
        actions.push(
            MenuItem::action(
                handoff.id("resume"),
                format!(
                    "Resume from {} · {}%",
                    handoff.source.name, handoff.source.percent
                ),
            )
            .symbol("book"),
        );
    }
    actions
}

impl CommandBar {
    pub(super) fn append_devices(&mut self, cx: &App) {
        let Some((tabs, more)) = self.host.synced_start(&self.window_id, cx) else {
            return;
        };
        self.synced_tabs = tabs;
        self.add_synced_tabs(cx);
        if !more && !self.synced_tabs.is_empty() {
            return;
        }
        let action = bay_runtime::bar_actions::BarAction {
            id: "allDevices".into(),
            title: if self.synced_tabs.is_empty() {
                "No recent tabs · View all devices"
            } else {
                "All devices"
            }
            .into(),
            icon: "macbook.and.iphone".into(),
            hint: None,
            keywords: Vec::new(),
        };
        self.items
            .push(bay_runtime::command_bar::action_row(&action));
        self.hosts.push(None);
        self.actions.push(action);
        self.sections.push((None, 1));
    }

    /// Lists the other devices' tabs that match, in a section after the rows.
    pub(super) fn add_synced_tabs(&mut self, cx: &App) {
        if self.synced_tabs.is_empty() {
            return;
        }
        let now = self.host.store(cx).now();
        self.sections
            .push((Some("On other devices"), self.synced_tabs.len()));
        for linked in &self.synced_tabs {
            let tab = &linked.page;
            let names = tab
                .sources
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let age = ago(tab.sources[0].seen_ms as f64, now);
            let status = if tab.offline { "Offline · " } else { "" };
            self.items.push(Suggestion::Result {
                title: tab.title.clone(),
                detail: format!("{status}{names} · {age} · {}", display_url(&tab.url)),
                image: None,
                url: tab.url.clone(),
            });
            self.hosts.push(None);
        }
    }

    pub(super) fn synced_row(&self, row: &Suggestion) -> Option<&LinkedTab> {
        let Suggestion::Result { url, .. } = row else {
            return None;
        };
        self.synced_tabs.iter().find(|t| t.page.url == *url)
    }

    pub(super) fn current_synced_tab(&self, row: &Suggestion, cx: &App) -> Option<LinkedTab> {
        let linked = self.synced_row(row)?;
        let tab = &linked.page;
        self.host
            .synced_tabs(&self.window_id, &tab.url, cx)
            .into_iter()
            .find(|result| {
                let candidate = &result.page;
                linked.sync_id == result.sync_id
                    && candidate.url == tab.url
                    && candidate.space_id == tab.space_id
                    && candidate.sources.iter().any(|source| {
                        tab.sources
                            .iter()
                            .any(|s| s.device_id == source.device_id && s.url == source.url)
                    })
            })
    }

    pub(super) fn synced_menu(
        &mut self,
        row: Suggestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.current_synced_tab(&row, cx) else {
            return self.stale_handoff(cx);
        };
        let b = self.host.store(cx);
        let mut actions = Vec::new();
        for source in &tab.page.sources {
            let Some(handoff) =
                Handoff::new(b, &self.window_id, &tab.page.space_id, &tab.sync_id, source)
            else {
                return self.stale_handoff(cx);
            };
            let age = ago(source.seen_ms as f64, b.now());
            let status = if tab.page.offline { "Offline · " } else { "" };
            let title = format!("{status}{} · {age}", source.name);
            let mut choices = handoff_actions(&handoff);
            choices.push(MenuItem::separator());
            choices
                .push(MenuItem::action(handoff.id("behind"), "Open in Background").symbol("plus"));
            choices.push(MenuItem::action(handoff.id("copy"), "Copy Link").symbol("link"));
            if tab.page.sources.len() == 1 {
                actions.push(MenuItem::action("synced-header", title).enabled(false));
                actions.extend(choices);
            } else {
                actions.push(MenuItem::submenu(title, choices));
            }
        }
        let bar = cx.weak_entity();
        let session = self.session.clone();
        bay_platform::menus::show(window, actions, cx, move |answer, cx| {
            let Ok(Some(action)) = answer else { return };
            let _ = bar.update(cx, |bar, cx| {
                if bar.session != session || !bar.is_open(cx) {
                    return;
                }
                if !bar.open_synced(&row, &action, Disposition::NewTab, cx) {
                    bar.stale_handoff(cx);
                }
            });
        });
    }

    pub(super) fn stale_handoff(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
        self.mark_stale_target(cx);
        self.host.toast(
            cx,
            &self.window_id,
            Toast::plain("Synced tab unavailable. Check the device, Space or Sync lock."),
        );
    }

    pub(super) fn open_synced(
        &mut self,
        row: &Suggestion,
        action: &str,
        disposition: Disposition,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(current) = self.current_synced_tab(row, cx) else {
            return false;
        };
        let w = &self.window_id;
        for source in &current.page.sources {
            let Some(handoff) = Handoff::new(
                self.host.store(cx),
                w,
                &current.page.space_id,
                &current.sync_id,
                source,
            ) else {
                return false;
            };
            if action == handoff.id("copy") {
                bay_widgets::copy_text(&source.url, cx);
                return true;
            }
            if handoff.resolve(action).is_none() {
                continue;
            }
            let opened = self.host.edit(cx, |b| {
                handoff.open(b, w, action, disposition, self.new_tab)
            });
            if let Some((id, outcome)) = opened {
                self.record_choice(row, cx);
                self.host.synced_tab_opened(&id, outcome, cx);
                return true;
            }
        }
        false
    }
}
