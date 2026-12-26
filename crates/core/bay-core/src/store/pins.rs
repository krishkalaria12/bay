//! Read-only projections for the phone's pins and folder previews.
use std::collections::{HashMap, HashSet};

use super::bookmarks::link_nodes;
use super::types::*;
use crate::input::suggest::display_url;
use crate::js::site_host;
use crate::unread::{Unread, pin_title, unread_from_title, unread_label};

#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct PinBadge {
    /// Saved name without a stale unread indicator.
    pub title: String,
    /// Missing means no badge. An empty string means a dot.
    pub label: Option<String>,
    pub hidden: bool,
}

/// Match complete addresses, so accounts on the same service never share a count.
fn recent_tabs<'a>(data: &'a BrowserData, space: &str) -> HashMap<&'a str, &'a BrowserTab> {
    let mut recent = HashMap::new();
    for tab in &data.tabs {
        if !tab.private && tab.space_id == space && !tab.url.is_empty() {
            let current = recent.entry(tab.url.as_str()).or_insert(tab);
            if tab.last_visit > current.last_visit
                || (tab.last_visit == current.last_visit && tab.id == data.active_tab_id)
            {
                *current = tab;
            }
        }
    }
    recent
}

pub(super) fn pin_badges(data: &BrowserData, space: &str) -> HashMap<String, PinBadge> {
    let tabs = recent_tabs(data, space);
    data.pinned_sites
        .iter()
        .filter(|p| p.space_id == space)
        .map(|pin| {
            let hidden = data
                .preferences
                .site_settings
                .get(&site_host(&pin.url))
                .is_some_and(|s| s.hide_unread);
            let label = tabs
                .get(pin.url.as_str())
                .filter(|_| !hidden)
                .and_then(|tab| unread_from_title(&pin.url, &tab.title))
                .map(|unread| match unread {
                    Unread::Count(count) => unread_label(count),
                    Unread::Dot => String::new(),
                });
            (
                pin.id.clone(),
                PinBadge {
                    title: pin_title(&pin.url, &pin.title),
                    label,
                    hidden,
                },
            )
        })
        .collect()
}

/// A pinned tab in the search sheet's row.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct SearchPin {
    /// What the apps open a pin with: it switches to the pin's own tab, or opens one and binds it.
    pub site: PinnedSite,
    /// The saved name without a stale unread indicator, or the address when it has none.
    pub name: String,
    /// The pin's own tab, awake or asleep, wherever it has gone since. Another tab on the same address isn't it.
    pub tab_id: Option<String>,
}

/// The space's Essentials, then its loose pinned rows, as the tab view orders them. Pins in folders stay there.
pub(super) fn search_pins(data: &BrowserData, space: &str) -> Vec<SearchPin> {
    let pins = |kind: PinKind| {
        data.pinned_sites
            .iter()
            .filter(move |pin| pin.space_id == space && pin.kind == kind && pin.folder_id.is_none())
    };
    pins(PinKind::Essential)
        .chain(pins(PinKind::Row))
        .map(|site| {
            let title = pin_title(&site.url, &site.title);
            SearchPin {
                name: if title.is_empty() {
                    display_url(&site.url)
                } else {
                    title
                },
                tab_id: bound_tab(data, site).map(|tab| tab.id.clone()),
                site: site.clone(),
            }
        })
        .collect()
}

/// The tab a pin is bound to, while it is open in the pin's space.
fn bound_tab<'a>(data: &'a BrowserData, pin: &PinnedSite) -> Option<&'a BrowserTab> {
    let id = data.pin_tabs.get(&pin.id)?;
    data.tabs
        .iter()
        .find(|tab| tab.id == *id && !tab.private && tab.space_id == pin.space_id)
}

#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderPreviewItem {
    pub title: String,
    pub url: String,
    pub location: String,
    pub tab_id: Option<String>,
}

fn location(tree: &Bookmarks, folder: &str, parent: &str) -> String {
    let mut id = parent;
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    while id != folder && seen.insert(id) {
        let Some(BookmarkNode::Folder {
            title,
            parent_id: Some(next),
            ..
        }) = tree.get(id)
        else {
            break;
        };
        names.push(title.as_str());
        id = next;
    }
    names.reverse();
    names.join(" › ")
}

pub(super) fn folder_preview(
    data: &BrowserData,
    space: &str,
    folder: &str,
    bookmarks: bool,
) -> Vec<FolderPreviewItem> {
    let tabs = recent_tabs(data, space);
    let visits: HashMap<_, _> = data
        .history
        .iter()
        .filter(|h| h.space_id == space)
        .map(|h| (h.url.as_str(), h.last_visit))
        .collect();
    let mut items = Vec::new();
    let mut add = |url: &str, title: &str, path: String, saved: i64, tab: Option<&BrowserTab>| {
        let visited = tab
            .map_or(0, |t| t.last_visit)
            .max(visits.get(url).copied().unwrap_or_default());
        items.push((
            (visited, saved),
            FolderPreviewItem {
                title: title.to_owned(),
                url: url.to_owned(),
                location: path,
                tab_id: tab.map(|t| t.id.clone()),
            },
        ));
    };
    if bookmarks {
        if let Some(tree) = data.bookmarks.get(space) {
            for node in link_nodes(tree, folder) {
                if let BookmarkNode::Url {
                    title,
                    url,
                    parent_id,
                    added_at,
                    ..
                } = node
                {
                    add(
                        url,
                        title,
                        location(tree, folder, parent_id),
                        *added_at,
                        tabs.get(url.as_str()).copied(),
                    );
                }
            }
        }
    } else if data
        .folders
        .iter()
        .any(|f| f.id == folder && f.space_id == space)
    {
        let mut represented = HashSet::new();
        for pin in data
            .pinned_sites
            .iter()
            .filter(|p| p.space_id == space && p.folder_id.as_deref() == Some(folder))
        {
            let tab = bound_tab(data, pin).or_else(|| tabs.get(pin.url.as_str()).copied());
            if let Some(tab) = tab {
                represented.insert(&tab.id);
            }
            add(
                &pin.url,
                &pin_title(&pin.url, &pin.title),
                String::new(),
                0,
                tab,
            );
        }
        for tab in &data.tabs {
            if !tab.private
                && tab.space_id == space
                && tab.folder_id.as_deref() == Some(folder)
                && !tab.url.is_empty()
                && !represented.contains(&tab.id)
            {
                add(&tab.url, &tab.title, String::new(), 0, Some(tab));
            }
        }
    }
    items.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    items.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::model::{PERSONAL_SPACE_ID as SPACE, create_tab, initial_browser_data};
    use crate::store::parse::{parse_preferences, preferences_json};

    const MAIL: &str = "https://mail.google.com/mail/u/0/#inbox";

    fn inbox() -> BrowserData {
        let mut tab = create_tab("mail", 10, MAIL, false, SPACE);
        tab.title = "Inbox (1,205) - Gmail".into();
        let mut data = initial_browser_data(tab, BrowserPreferences::default());
        data.folders.push(BrowserFolder {
            id: "work".into(),
            space_id: SPACE.into(),
            name: "Work".into(),
        });
        data.pinned_sites.push(PinnedSite {
            id: "pin".into(),
            url: MAIL.into(),
            title: "Inbox (1) - Gmail".into(),
            favicon: None,
            space_id: SPACE.into(),
            kind: PinKind::Row,
            folder_id: Some("work".into()),
        });
        data
    }

    #[test]
    fn badges_follow_cached_titles_and_clear_without_using_the_pinned_title() {
        let mut data = inbox();
        let badge = |data: &BrowserData| pin_badges(data, SPACE).remove("pin").unwrap();
        assert_eq!(badge(&data).label.as_deref(), Some("999+"));
        assert_eq!(badge(&data).title, "Inbox - Gmail");
        data.tabs[0].title = "Inbox (8) - Gmail".into();
        assert_eq!(badge(&data).label.as_deref(), Some("8"));
        data.tabs[0].title = "Inbox - Gmail".into();
        assert_eq!(badge(&data).label, None);
        data.tabs.clear();
        assert_eq!(badge(&data).label, None);
        for title in ["2026 Annual Report", "(2026) Annual Report"] {
            assert_eq!(unread_from_title("https://books.example/", title), None);
        }
        assert_eq!(pin_title("https://discord.com/", "• Discord"), "Discord");
    }

    #[test]
    fn hiding_a_sites_badges_round_trips_without_muting_other_hosts() {
        let mut data = inbox();
        data.preferences.site_settings.insert(
            "mail.google.com".into(),
            SiteSetting {
                hide_unread: true,
                ..SiteSetting::EMPTY
            },
        );
        data.preferences = parse_preferences(&preferences_json(&data.preferences));
        let badge = &pin_badges(&data, SPACE)["pin"];
        assert!(badge.hidden);
        assert_eq!(badge.label, None);
        assert_eq!(badge.title, "Inbox - Gmail");
        data.pinned_sites[0].url = "https://app.slack.com/".into();
        data.tabs[0].url.clone_from(&data.pinned_sites[0].url);
        data.tabs[0].title = "* Slack".into();
        assert_eq!(pin_badges(&data, SPACE)["pin"].label.as_deref(), Some(""));
    }

    #[test]
    fn a_pin_and_its_tab_appear_once_and_private_or_other_spaces_cannot_supply_badges_or_targets() {
        let mut data = inbox();
        data.tabs[0].folder_id = Some("work".into());
        let mut private = create_tab("secret", 30, MAIL, true, SPACE);
        private.title = "Inbox (13) - Gmail".into();
        let mut other = create_tab("other", 20, MAIL, false, "second");
        other.title = "Inbox (7) - Gmail".into();
        data.tabs.extend([private, other]);
        let pages = folder_preview(&data, SPACE, "work", false);
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].tab_id.as_deref(), Some("mail"));
        assert_eq!(
            pin_badges(&data, SPACE)["pin"].label.as_deref(),
            Some("999+")
        );
        data.tabs.remove(0);
        assert_eq!(folder_preview(&data, SPACE, "work", false)[0].tab_id, None);
        assert_eq!(pin_badges(&data, SPACE)["pin"].label, None);
        assert!(folder_preview(&data, "second", "work", false).is_empty());
    }

    #[test]
    fn search_shows_essentials_then_loose_rows_with_their_own_tabs() {
        let mut data = inbox();
        let mut pin = |id: &str, title: &str, kind: PinKind, space: &str| {
            data.pinned_sites.push(PinnedSite {
                id: id.into(),
                url: format!("https://{id}.example/"),
                title: title.into(),
                favicon: None,
                space_id: space.into(),
                kind,
                folder_id: None,
            });
        };
        pin("row", "", PinKind::Row, SPACE);
        pin("chat", "(3) Chat", PinKind::Essential, SPACE);
        pin("news", "News", PinKind::Row, SPACE);
        pin("away", "Away", PinKind::Essential, "second");
        // The row's own tab has moved on; another tab on the news pin's address is not that pin's.
        for (id, url, private) in [
            ("t-row", "https://elsewhere.example/", false),
            ("t-news", "https://news.example/", false),
            ("t-chat", "https://chat.example/", true),
        ] {
            data.tabs.push(create_tab(id, 5, url, private, SPACE));
        }
        for (pin, tab) in [("row", "t-row"), ("chat", "t-chat"), ("gone", "t-news")] {
            data.pin_tabs.insert(pin.into(), tab.into());
        }
        let pins = search_pins(&data, SPACE);
        let seen: Vec<_> = pins
            .iter()
            .map(|pin| {
                (
                    pin.site.id.as_str(),
                    pin.name.as_str(),
                    pin.tab_id.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("chat", "Chat", None),
                ("row", "row.example", Some("t-row")),
                ("news", "News", None),
            ]
        );
        assert_eq!(search_pins(&data, "second").len(), 1);
        assert!(search_pins(&data, "none").is_empty());
    }

    #[test]
    fn nested_bookmarks_use_relative_paths_and_recent_tabs_without_changing_the_tree() {
        let mut data = inbox();
        let folder = |id: &str, parent: &str, children: &[&str]| BookmarkNode::Folder {
            id: id.into(),
            title: id.into(),
            parent_id: Some(parent.into()),
            children: children.iter().map(|id| (*id).to_owned()).collect(),
            added_at: 0,
        };
        let link = |id: &str, parent: &str, url: &str| BookmarkNode::Url {
            id: id.into(),
            title: id.into(),
            parent_id: parent.into(),
            url: url.into(),
            added_at: 0,
        };
        let tree = data.bookmarks.get_mut(SPACE).unwrap();
        for node in [
            folder("Work", "bookmarks", &["News", "Projects"]),
            link("News", "Work", "https://news.example/"),
            folder("Projects", "Work", &["Updates"]),
            folder("Updates", "Projects", &["Inbox"]),
            link("Inbox", "Updates", MAIL),
        ] {
            tree.insert(node.id().to_owned(), node);
        }
        let before = data.clone();
        let pages = folder_preview(&data, SPACE, "Work", true);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].title, "Inbox");
        assert_eq!(pages[0].location, "Projects › Updates");
        assert_eq!(pages[0].tab_id.as_deref(), Some("mail"));
        assert!(pages[1].location.is_empty());
        assert_eq!(pages[1].tab_id, None);
        assert_eq!(data, before);
    }
}
