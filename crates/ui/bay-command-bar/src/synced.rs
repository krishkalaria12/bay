//! Synced tabs use the normal result list, keyboard navigation and actions menu. All filtering is local.
use bay_core::input::suggest::{Suggestion, display_url};
use bay_core::sync::tab_search::SyncedTabMatch;
use bay_host::HostExt;
use bay_runtime::palette_menu::PaletteAction;
use bay_runtime::settings_panes::sync::ago;
use bay_state::store::{CreateWindow, NewTab};
use gpui::{App, Context, Window};

use super::{CommandBar, Disposition, Side, title_of};

impl CommandBar {
    pub(super) fn add_synced_tabs(&mut self, query: &str, cx: &App) {
        if query.is_empty() {
            return;
        }
        self.synced_tabs = self.host.synced_tabs(&self.window_id, query, cx);
        if self.synced_tabs.is_empty() {
            return;
        }
        let now = self.host.store(cx).now();
        self.sections
            .push((Some("On other devices"), self.synced_tabs.len()));
        for tab in &self.synced_tabs {
            let names = tab
                .sources
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let age = ago(tab.sources[0].active_ms as f64, now);
            self.items.push(Suggestion::Result {
                title: tab.title.clone(),
                detail: format!("{names} · {age} · {}", display_url(&tab.url)),
                image: None,
                url: tab.url.clone(),
            });
            self.details.push(None);
            self.hosts.push(None);
        }
    }

    pub(super) fn synced_row(&self, row: &Suggestion) -> Option<&SyncedTabMatch> {
        let Suggestion::Result { url, .. } = row else {
            return None;
        };
        self.synced_tabs.iter().find(|t| t.url == *url)
    }

    pub(super) fn synced_menu(
        &mut self,
        row: Suggestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.synced_row(&row) else {
            return;
        };
        let now = self.host.store(cx).now();
        let mut actions = Vec::new();
        for source in &tab.sources {
            let age = ago(source.active_ms as f64, now);
            actions.push(PaletteAction::new(
                &format!("device:{}", source.device_id),
                format!("Open from {} · {age}", source.name),
                "plus.square.on.square",
            ));
            if source.percent > 0 {
                actions.push(PaletteAction::new(
                    &format!("resume:{}", source.device_id),
                    format!("Resume at {}% · {}", source.percent, source.name),
                    "book",
                ));
            }
        }
        actions.push(
            PaletteAction::new(
                &format!("behind:{}", tab.sources[0].device_id),
                "Open in Background Tab",
                "plus",
            )
            .separator(true),
        );
        actions.push(PaletteAction::new("copy", "Copy Link", "link"));
        self.open_menu(Side::Right, title_of(&row), actions, Some(row), window, cx);
    }

    /// A device can disconnect while its menu is visible. Look up the ID again before creating a tab.
    pub(super) fn open_synced(
        &mut self,
        row: &Suggestion,
        action: &str,
        disposition: Disposition,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((verb, id)) = action.split_once(':') else {
            return false;
        };
        let Some(url) = self.synced_row(row).map(|t| t.url.clone()) else {
            return false;
        };
        let w = &self.window_id;
        let Some(source) = self
            .host
            .synced_tabs(w, &url, cx)
            .into_iter()
            .find(|tab| tab.url == url)
            .and_then(|tab| tab.sources.into_iter().find(|s| s.device_id == id))
        else {
            return false;
        };
        let background = verb == "behind";
        let opened = self.host.edit(cx, |b| {
            if disposition == Disposition::NewWindow {
                let space_id = b.windows.get(w)?.space_id.clone();
                b.close_panel(w);
                let created = b.create_window(CreateWindow {
                    space_id: Some(space_id),
                    url: Some(url),
                    ..Default::default()
                });
                return b.active_tab_id(&created, None);
            }
            if !background {
                if self.new_tab {
                    return b.submit_new_tab_panel(w, &url);
                }
                b.close_panel(w);
            }
            b.new_tab(
                w,
                NewTab {
                    url: Some(url),
                    background,
                    ..Default::default()
                },
            )
        });
        if let Some(tab) = opened {
            self.record_choice(row, cx);
            self.host.synced_tab_opened(
                &tab,
                if verb == "resume" { source.percent } else { 0 },
                cx,
            );
            return true;
        }
        false
    }
}
