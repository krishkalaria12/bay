//! What the start page lists: the pages visited last, those open on the owner's other devices, and what its Add tile
//! offers and adds.

use std::collections::HashSet;
use std::sync::Arc;

use super::handle::BrowserStore;
use super::types::*;
use super::{Action, TabEdit};
use crate::input::address::{is_web_url, page_title, resolve_address, site_name};
use crate::input::engines::{SearchEngine, search_url};
use crate::sync::service::{SyncStatus, SyncView};
use crate::sync::tab_search::{RemoteTab, RemoteTabs};

/// A page older than this is no longer where anyone stopped.
const STILL_OPEN_MS: i64 = 24 * 60 * 60 * 1000;

/// The pages open on another device.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DevicePages {
    pub seen_ms: i64,
    pub device_id: String,
    pub name: String,
    /// The one used last first.
    pub pages: Vec<RemoteTab>,
}

/// A page the start page's Add tile offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageOffer {
    pub url: String,
    pub title: String,
}

/// The last pages open on each of the owner's other devices, the device used last first and at most `limit` a device.
/// None while Sync, or its tabs, is off, and none a day old. Devices never publish their private tabs.
#[uniffi::export]
pub fn device_pages(sync: SyncView, now: i64, limit: u32) -> Vec<DevicePages> {
    if sync.status == SyncStatus::Off || !sync.types.tabs {
        return Vec::new();
    }
    let mut devices: Vec<(i64, DevicePages)> = sync
        .remote_tabs
        .into_iter()
        .filter_map(|device| recent_tabs(device, now - STILL_OPEN_MS, limit as usize))
        .collect();
    devices.sort_by_key(|(used, _)| std::cmp::Reverse(*used));
    devices.into_iter().map(|(_, device)| device).collect()
}

fn recent_tabs(device: RemoteTabs, since: i64, limit: usize) -> Option<(i64, DevicePages)> {
    // A tab that never said when it was used was open when the device was last seen.
    let seen = device.last_seen_ms.min(since + STILL_OPEN_MS);
    if seen <= 0 || seen < since {
        return None;
    }
    let used = |tab: &RemoteTab| {
        if tab.active_ms > 0 {
            tab.active_ms
        } else {
            seen
        }
    };
    let mut pages = device.tabs;
    pages.retain(|tab| used(tab) >= since && is_web_url(&tab.url));
    pages.sort_by_key(|tab| std::cmp::Reverse(used(tab)));
    let mut urls = HashSet::new();
    pages.retain(|page| urls.insert(crate::sync::tab_search::tab_identity(&page.url)));
    pages.truncate(limit);
    let last = seen.max(used(pages.first()?));
    Some((
        last,
        DevicePages {
            seen_ms: seen,
            device_id: device.device_id,
            name: device.name,
            pages,
        },
    ))
}

/// The sites of a space's Essentials.
fn essential_sites(data: &BrowserData, space_id: &str) -> HashSet<String> {
    data.pinned_sites
        .iter()
        .filter(|pin| pin.space_id == space_id && pin.kind == PinKind::Essential)
        .map(|pin| site_name(&pin.url))
        .collect()
}

#[uniffi::export]
impl BrowserStore {
    /// The last page visited on each site of a space, newest first. `beside_essentials` leaves out the sites its
    /// Essentials already open.
    pub fn recent_pages(
        &self,
        space_id: String,
        limit: u32,
        beside_essentials: bool,
    ) -> Vec<HistoryEntry> {
        self.read(|data| {
            let mut seen = if beside_essentials {
                essential_sites(data, &space_id)
            } else {
                HashSet::new()
            };
            data.history
                .iter()
                .filter(|entry| entry.space_id == space_id && seen.insert(site_name(&entry.url)))
                .take(limit as usize)
                .cloned()
                .collect()
        })
    }

    /// What the Add tile offers for what is typed: the space's open pages, then those visited most, one a site. The
    /// sites of its Essentials are left out.
    pub fn essential_offers(&self, space_id: String, typed: String, limit: u32) -> Vec<PageOffer> {
        let typed = typed.trim().to_lowercase();
        self.read(|data| {
            let mut seen = essential_sites(data, &space_id);
            let open = data
                .tabs
                .iter()
                .filter(|tab| tab.space_id == space_id && !tab.url.is_empty())
                .map(|tab| (&tab.url, &tab.title));
            let mut visited: Vec<&HistoryEntry> = data
                .history
                .iter()
                .filter(|entry| entry.space_id == space_id)
                .collect();
            visited.sort_by_key(|entry| std::cmp::Reverse(entry.visits));
            open.chain(visited.into_iter().map(|entry| (&entry.url, &entry.title)))
                .filter(|(url, _)| is_web_url(url))
                .map(|(url, title)| PageOffer {
                    url: url.clone(),
                    title: page_title(title, url),
                })
                .filter(|page| {
                    page.title.to_lowercase().contains(&typed)
                        || page.url.to_lowercase().contains(&typed)
                })
                .filter(|page| seen.insert(site_name(&page.url)))
                .take(limit as usize)
                .collect()
        })
    }

    /// The address typed at the Add tile. None for words to search for, and for a page that is an Essential already.
    pub fn essential_address(
        &self,
        space_id: String,
        typed: String,
        engine: SearchEngine,
    ) -> Option<String> {
        let typed = typed.trim();
        if typed.is_empty() {
            return None;
        }
        let url = resolve_address(typed, &engine).filter(|url| is_web_url(url))?;
        let taken = self.read(|data| {
            data.pinned_sites.iter().any(|pin| {
                pin.space_id == space_id && pin.kind == PinKind::Essential && pin.url == url
            })
        });
        (!taken && url != search_url(&engine.url, typed)).then_some(url)
    }

    /// Puts a page after a space's Essentials. One pinned as a row already moves up instead: a space has one pin of an
    /// address. `undo_tab_edit` takes it back. None when it is an Essential already or can't be one.
    pub fn add_essential(
        &self,
        space_id: String,
        pin_id: String,
        url: String,
        title: String,
    ) -> Option<Arc<TabEdit>> {
        if !is_web_url(&url) {
            return None;
        }
        let action = self.read(|data| {
            let mut own = data.pinned_sites.iter().filter(|p| p.space_id == space_id);
            let Some(pin) = own.clone().find(|pin| pin.url == url) else {
                return data
                    .spaces
                    .iter()
                    .any(|space| space.id == space_id)
                    .then(|| Action::AddPin {
                        site: PinnedSite {
                            id: pin_id,
                            title: if title.trim().is_empty() {
                                site_name(&url)
                            } else {
                                title
                            },
                            url,
                            favicon: None,
                            space_id: space_id.clone(),
                            kind: PinKind::Essential,
                            folder_id: None,
                        },
                        index: data.pinned_sites.len() as i64,
                    });
            };
            (pin.kind == PinKind::Row).then(|| Action::MovePin {
                id: pin.id.clone(),
                kind: PinKind::Essential,
                folder_id: None,
                beside: own
                    .rfind(|pin| pin.kind == PinKind::Essential)
                    .map(|pin| pin.id.clone()),
                after: true,
            })
        })?;
        self.edit_tabs(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::engines::built_in_engines;
    use crate::store::model::create_tab;
    use crate::sync::phone::engine::SyncTypes;

    const SPACE: &str = "personal";
    const HOUR: i64 = 60 * 60 * 1000;

    fn open() -> (tempfile::TempDir, Arc<BrowserStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = BrowserStore::open(dir.path().to_str().unwrap().into(), "start".into(), 1);
        (dir, store)
    }

    fn visit(store: &BrowserStore, url: &str, title: &str, now: i64) {
        store.dispatch(Action::Visit {
            space_id: SPACE.into(),
            url: url.into(),
            title: title.into(),
            favicon: None,
            now,
        });
    }

    fn add(store: &BrowserStore, id: &str, url: &str) -> Option<Arc<TabEdit>> {
        store.add_essential(SPACE.into(), id.into(), url.into(), String::new())
    }

    fn essentials(store: &BrowserStore) -> Vec<String> {
        store
            .pinned_sites(SPACE.into())
            .into_iter()
            .filter(|pin| pin.kind == PinKind::Essential)
            .map(|pin| pin.title)
            .collect()
    }

    #[test]
    fn recent_pages_are_one_a_site_beside_the_essentials() {
        let (_dir, store) = open();
        visit(&store, "https://a.example/1", "", 1);
        visit(&store, "https://a.example/2", "", 2);
        visit(&store, "https://b.example/1", "", 3);
        visit(&store, "https://c.example/1", "", 4);
        add(&store, "p", "https://b.example/").unwrap();
        let recent = |limit, beside| -> Vec<String> {
            store
                .recent_pages(SPACE.into(), limit, beside)
                .into_iter()
                .map(|page| page.url)
                .collect()
        };
        assert_eq!(
            recent(5, true),
            ["https://c.example/1", "https://a.example/2"]
        );
        assert_eq!(
            recent(2, false),
            ["https://c.example/1", "https://b.example/1"]
        );
    }

    fn device(name: &str, seen: i64, tabs: &[(&str, i64)]) -> RemoteTabs {
        RemoteTabs {
            device_id: name.into(),
            name: name.into(),
            last_seen_ms: seen,
            tabs: tabs
                .iter()
                .map(|(url, active_ms)| RemoteTab {
                    url: (*url).into(),
                    title: String::new(),
                    active_ms: *active_ms,
                    percent: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn device_pages_are_the_last_ones_open_within_a_day() {
        let now = 100 * HOUR;
        let mut sync = SyncView {
            status: SyncStatus::Offline,
            last_synced_at: None,
            devices: Vec::new(),
            remote_tabs: vec![
                device("Old", now - 30 * HOUR, &[("https://old.example/", 0)]),
                device("Tablet", now - 5 * HOUR, &[("https://t.example/", 0)]),
                device(
                    "MacBook",
                    now - HOUR,
                    &[
                        ("https://a.example/", now - 3 * HOUR),
                        ("https://stale.example/", now - 25 * HOUR),
                        ("https://b.example/", now - 2 * HOUR),
                        ("bay://settings", now - HOUR),
                        ("https://c.example/", 0),
                    ],
                ),
            ],
            types: SyncTypes {
                tabs: true,
                bookmarks: true,
                history: true,
            },
            pairing: None,
        };
        let found = device_pages(sync.clone(), now, 2);
        let names: Vec<&str> = found.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(names, ["MacBook", "Tablet"]);
        let pages: Vec<&str> = found[0].pages.iter().map(|tab| tab.url.as_str()).collect();
        assert_eq!(pages, ["https://c.example/", "https://b.example/"]);
        assert_eq!(found[0].seen_ms, now - HOUR);
        sync.remote_tabs
            .push(device("Desktop", now, &[("https://d.example/", now)]));
        assert_eq!(device_pages(sync.clone(), now, 3).len(), 3);
        sync.remote_tabs.truncate(2);
        let one = device_pages(sync.clone(), now, 3);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].name, "Tablet");
        sync.remote_tabs.clear();
        assert!(device_pages(sync.clone(), now, 3).is_empty());
        sync.remote_tabs
            .push(device("Desktop", now, &[("https://d.example/", now)]));
        sync.types.tabs = false;
        assert!(device_pages(sync.clone(), now, 2).is_empty());
        sync.types.tabs = true;
        sync.status = SyncStatus::Off;
        assert!(device_pages(sync, now, 2).is_empty());
    }

    #[test]
    fn the_add_tile_offers_open_pages_then_the_most_visited() {
        let (_dir, store) = open();
        store.dispatch(Action::NewTab {
            tab: create_tab("t", 1, "https://open.example/", false, SPACE),
            background: true,
        });
        store.dispatch(Action::NewTab {
            tab: create_tab("secret", 1, "https://secret.example/", true, SPACE),
            background: true,
        });
        visit(&store, "https://once.example/", "Once", 9);
        for now in 1..4 {
            visit(&store, "https://often.example/", "Often", now);
        }
        let offers = |typed: &str| -> Vec<String> {
            store
                .essential_offers(SPACE.into(), typed.into(), 12)
                .into_iter()
                .map(|page| page.title)
                .collect()
        };
        assert_eq!(offers(""), ["open.example", "Often", "Once"]);
        assert_eq!(offers(" ONCE "), ["Once"]);
        add(&store, "p", "https://often.example/home").unwrap();
        assert_eq!(offers(""), ["open.example", "Once"]);
    }

    #[test]
    fn an_address_typed_becomes_an_essential_that_undo_takes_back() {
        let (_dir, store) = open();
        let address = |typed: &str| {
            store.essential_address(SPACE.into(), typed.into(), built_in_engines().remove(0))
        };
        assert_eq!(address("red pandas"), None);
        assert_eq!(address("  "), None);
        let url = address(" example.com ").unwrap();
        assert_eq!(url, "https://example.com/");
        let edit = add(&store, "p1", &url).unwrap();
        assert_eq!(essentials(&store), ["example.com"]);
        assert_eq!(address("example.com"), None);
        assert!(add(&store, "p2", &url).is_none());
        assert!(add(&store, "p2", "about:blank").is_none());
        assert!(store.undo_tab_edit(edit));
        assert!(essentials(&store).is_empty());
    }

    #[test]
    fn a_pinned_row_moves_up_and_back() {
        let (_dir, store) = open();
        let row = PinnedSite {
            id: "row".into(),
            url: "https://row.example/".into(),
            title: "Row".into(),
            favicon: None,
            space_id: SPACE.into(),
            kind: PinKind::Row,
            folder_id: None,
        };
        store.dispatch(Action::AddPin {
            site: row.clone(),
            index: 0,
        });
        add(&store, "p", "https://a.example/").unwrap();
        let edit = add(&store, "new", &row.url).unwrap();
        assert_eq!(essentials(&store), ["a.example", "Row"]);
        assert!(store.undo_tab_edit(edit));
        assert_eq!(store.pinned_sites(SPACE.into())[0], row);
    }
}
