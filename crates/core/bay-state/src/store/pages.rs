//! What a tab's page does: navigating, the engine's reports of it, its icon (store/tabs.ts).

use super::{Browser, Effect, TabLive};
use crate::model::{EnginePick, Navigation, NewTabHistory, Tab};
use crate::number::JsNumber;

/// What `update_tab` changes; a field left `None` stays as it is. `Some(None)` clears an optional field.
#[derive(Clone, Debug, Default)]
pub struct TabPatch {
    pub url: Option<String>,
    pub title: Option<String>,
    pub favicon: Option<Option<String>>,
    pub navigation: Option<Option<Navigation>>,
    pub adopt_id: Option<Option<String>>,
    pub wake_adopt_id: Option<Option<String>>,
    pub last_active_at: Option<f64>,
    pub pinned_row: Option<Option<bool>>,
    pub kept: Option<Option<bool>>,
    pub muted: Option<bool>,
    pub zoom: Option<f64>,
    pub custom_title: Option<Option<String>>,
    pub custom_icon: Option<Option<String>>,
    pub pinned_url: Option<Option<String>>,
    pub opener_id: Option<Option<String>>,
    pub unloaded: Option<Option<bool>>,
    pub engine: Option<Option<String>>,
    pub engine_pick: Option<Option<EnginePick>>,
    pub new_tab_history: Option<Option<NewTabHistory>>,
}

/// What `update_live` changes.
#[derive(Clone, Debug, Default)]
pub struct LivePatch {
    pub is_loading: Option<bool>,
    pub pending_site_change: Option<bool>,
    pub progress: Option<f64>,
    pub can_go_back: Option<bool>,
    pub can_go_forward: Option<bool>,
    pub playing_audio: Option<bool>,
    pub theme_color: Option<Option<String>>,
}

fn set<T>(field: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *field = value;
    }
}

fn apply(t: &mut Tab, p: TabPatch) {
    set(&mut t.url, p.url);
    set(&mut t.title, p.title);
    set(&mut t.favicon, p.favicon);
    set(&mut t.navigation, p.navigation);
    set(&mut t.adopt_id, p.adopt_id);
    set(&mut t.wake_adopt_id, p.wake_adopt_id);
    set(&mut t.last_active_at, p.last_active_at.map(JsNumber));
    set(&mut t.pinned_row, p.pinned_row);
    set(&mut t.kept, p.kept);
    set(&mut t.muted, p.muted);
    set(&mut t.zoom, p.zoom.map(JsNumber));
    set(&mut t.custom_title, p.custom_title);
    set(&mut t.custom_icon, p.custom_icon);
    set(&mut t.pinned_url, p.pinned_url);
    set(&mut t.opener_id, p.opener_id);
    set(&mut t.unloaded, p.unloaded);
    set(&mut t.engine, p.engine);
    set(&mut t.engine_pick, p.engine_pick);
    set(&mut t.new_tab_history, p.new_tab_history);
}

fn apply_live(l: &mut TabLive, p: LivePatch) {
    set(&mut l.is_loading, p.is_loading);
    set(&mut l.pending_site_change, p.pending_site_change);
    if !l.is_loading {
        l.pending_site_change = false;
    }
    set(&mut l.progress, p.progress);
    set(&mut l.can_go_back, p.can_go_back);
    set(&mut l.can_go_forward, p.can_go_forward);
    set(&mut l.playing_audio, p.playing_audio);
    set(&mut l.theme_color, p.theme_color);
}

impl Browser {
    /// The app opens these addresses itself (settings, the new tab panel, a shared collection's link) instead of a
    /// tab loading them: `handles` answers which, and each goes out as `Effect::OpenAppUrl`.
    pub fn set_app_urls(&mut self, handles: fn(&str) -> bool) {
        self.app_urls = Some(handles);
    }

    pub(crate) fn opens_app_url(&mut self, url: &str, window_id: &str) -> bool {
        let handled = self.app_urls.is_some_and(|handles| handles(url));
        if handled {
            self.effects.push(Effect::OpenAppUrl {
                url: url.to_owned(),
                window_id: window_id.to_owned(),
            });
        }
        handled
    }

    /// Loads typed text or an address in the tab.
    pub fn navigate(&mut self, id: &str, input: &str, user_initiated: bool) {
        let url = self.resolve_input(input);
        let Some(tab) = self.tabs.get(id).cloned() else {
            return;
        };
        if url.is_empty() {
            return;
        }
        if self.opens_app_url(&url, &tab.window_id) {
            // An app address may open a new command bar session instead of loading the page.
            self.close_panel(&tab.window_id);
            return;
        }
        // Typing an address starts a new task (a New Tab page gets one lookup first, as in Chrome).
        if user_initiated && !tab.url.is_empty() {
            let key = self.tab_list_key(&tab);
            self.forget_openers(&key, None);
        }
        let opener = self.tabs[id].opener_id.clone();
        let mut next = tab.clone();
        // A new address supersedes a page the tab kept to load when shown.
        next.unloaded = None;
        next.wake_adopt_id = None;
        next.new_tab_history = None;
        next.opener_id = opener;
        next.navigation = Some(self.navigation_to(&url, user_initiated));
        if next.url.is_empty() {
            next.url.clone_from(&url);
        }
        // A typed address opens in its site's engine; moving engines drops the page the tab adopted.
        if user_initiated {
            let engine = self.typed_navigation_engine(&tab, &url);
            if engine != self.tab_engine(id) {
                next.adopt_id = None;
            }
            next.engine = Some(engine);
        }
        // A pick (Reopen in…) holds for its site: an address on another site drops it.
        if tab.engine_pick.is_some() && super::tab_pick(&tab, &url).is_none() {
            next.engine_pick = None;
        }
        self.tabs.insert(id.to_owned(), next);
        self.close_panel(&tab.window_id);
    }

    /// A tab shown with an address and no page yet loads it (runtime/tabCommands.ts wakeTab).
    pub fn wake_tab(&mut self, id: &str) {
        let Some(tab) = self.tabs.get(id) else { return };
        if tab.url.is_empty() || tab.is_loaded() {
            return;
        }
        if tab.wake_adopt_id.is_some() {
            let tab = &mut self.tabs[id];
            tab.adopt_id = tab.wake_adopt_id.take();
        } else {
            let navigation = self.navigation_to(&tab.url, false);
            self.tabs[id].navigation = Some(navigation);
        }
        self.tabs[id].unloaded = None;
    }

    /// Every pane a window shows loads, not only its shown tab (TabPageCard's panes effect): a split's other tabs,
    /// restored or created without a page, get theirs when the split shows.
    pub fn wake_shown_panes(&mut self) {
        if self.splits.is_empty() {
            return;
        }
        let panes: Vec<(String, String)> = self
            .windows
            .keys()
            .filter_map(|w| Some((w, self.split_of(self.active_tab_id_ref(w, None)?)?)))
            .flat_map(|(window, split)| split.tab_ids.iter().map(move |id| (window, id)))
            .filter(|(_, id)| {
                self.tabs.get(*id).is_some_and(|tab| {
                    !self.windows.contains_key(&tab.window_id)
                        || (!tab.url.is_empty() && !tab.is_loaded())
                })
            })
            .map(|(window, id)| (window.clone(), id.clone()))
            .collect();
        for (window, id) in panes {
            if let Some(tab) = self.tabs.get_mut(&id)
                && !self.windows.contains_key(&tab.window_id)
            {
                tab.window_id = window;
            }
            self.wake_tab(&id);
        }
    }

    /// Changes the tab, and its live state in the same update.
    pub fn update_tab(&mut self, id: &str, patch: TabPatch, live: Option<LivePatch>) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let url_changes = patch.url.as_ref().is_some_and(|u| *u != tab.url);
        // Loading something else supersedes the page the tab kept to load when shown.
        let supersedes = tab.wake_adopt_id.is_some()
            && patch.wake_adopt_id.is_none()
            && (matches!(patch.navigation, Some(Some(_)))
                || matches!(patch.adopt_id, Some(Some(_)))
                || url_changes);
        // Only a URL change needs the old page and the rest of the store
        // together (site mutes and pinned destinations).
        if let Some(url) = patch.url.as_deref().filter(|_| url_changes) {
            let mut next = tab.clone();
            if tab.url.split('#').next() != url.split('#').next() {
                next.favicon = None;
            }
            self.on_url_change(&mut next, url);
            self.tabs[id] = next;
        }
        let tab = &mut self.tabs[id];
        apply(tab, patch);
        if supersedes {
            tab.wake_adopt_id = None;
        }
        if let Some(live) = live {
            self.update_live(id, live);
        }
    }

    pub fn update_live(&mut self, id: &str, patch: LivePatch) {
        if let Some(live) = self.live.get_mut(id) {
            apply_live(live, patch);
        }
    }

    /// Back past a page opened from a New Tab page shows that New Tab page again, the page kept behind it for Forward
    /// (tabCommands.ts showNewTab). `first` is the history's first page, when Back went more than one step.
    pub fn show_new_tab(&mut self, id: &str, first: Option<(&str, &str)>) -> bool {
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        if tab.url.is_empty() || tab.new_tab_history.is_some() {
            return false;
        }
        let (url, title) = first.unwrap_or((&tab.url, &tab.title));
        let kept = NewTabHistory {
            url: url.to_owned(),
            title: title.to_owned(),
            favicon: tab.favicon.clone(),
            extra: Default::default(),
        };
        let internal = crate::model::internal_page_of(tab.destination()).is_some();
        self.update_tab(
            id,
            TabPatch {
                new_tab_history: Some(Some(kept)),
                url: Some(String::new()),
                title: Some(String::new()),
                favicon: Some(None),
                navigation: internal.then_some(None),
                ..Default::default()
            },
            None,
        );
        true
    }

    /// Forward from that New Tab page: the kept page shows again (hideNewTab).
    pub fn hide_new_tab(&mut self, id: &str) -> bool {
        let Some(kept) = self.tabs.get(id).and_then(|t| t.new_tab_history.clone()) else {
            return false;
        };
        self.update_tab(
            id,
            TabPatch {
                url: Some(kept.url),
                title: Some(kept.title),
                favicon: Some(kept.favicon),
                new_tab_history: Some(None),
                ..Default::default()
            },
            None,
        );
        true
    }

    /// The engine's report of the tab's page. The engine records the visit in its history itself.
    pub fn navigated(&mut self, id: &str, url: &str, title: &str, mut live: LivePatch) {
        // A page has no colour of its own while it reloads: it keeps the last one until the load ends, or the window
        // would flash its space's colour.
        if live.is_loading == Some(true)
            && matches!(live.theme_color, Some(None))
            && let Some(held) = self.live.get(id).and_then(|l| l.theme_color.clone())
        {
            live.theme_color = Some(Some(held));
        }
        let kept = self.tabs.get(id).and_then(|t| t.new_tab_history.clone());
        // Behind a New Tab page shown by Back, the kept page only refreshes its title; going anywhere else drops it.
        let patch = match kept {
            Some(kept) if kept.url == url => TabPatch {
                new_tab_history: Some(Some(NewTabHistory {
                    title: title.to_owned(),
                    ..kept
                })),
                ..Default::default()
            },
            kept => TabPatch {
                url: Some(url.to_owned()),
                title: Some(title.to_owned()),
                new_tab_history: kept.map(|_| None),
                ..Default::default()
            },
        };
        self.update_tab(id, patch, Some(live));
    }

    /// The page's icon. The engine keeps it with the page.
    pub fn favicon_changed(&mut self, id: &str, favicon: &str) {
        let favicon = (!favicon.is_empty()).then(|| favicon.to_owned());
        let kept = self.tabs.get(id).and_then(|t| t.new_tab_history.clone());
        let patch = match kept {
            Some(kept) => TabPatch {
                new_tab_history: Some(Some(NewTabHistory { favicon, ..kept })),
                ..Default::default()
            },
            None => TabPatch {
                favicon: Some(favicon),
                ..Default::default()
            },
        };
        self.update_tab(id, patch, None);
    }
}
