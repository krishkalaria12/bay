//! Share links for tabs (lib/sharedLinkEncoding.ts): a folder, a split or a selection as a snapshot link to copy, and
//! an opened link's collection added to Bay as a folder. The token is bay-core's shared_collection; asking first and
//! the clipboard are the app's.

use bay_core::shared_collection::{self as codec, CollectionKind, SharedCollection, SharedItem};
use bay_state::Browser;
use bay_state::store::{SharedItem as StoreItem, is_incognito_space};

/// What's shared (CollectionSource).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionSource {
    Folder(String),
    Split(String),
    Selection(Vec<String>),
}

fn link(b: &Browser, id: &str) -> Result<SharedItem, String> {
    let tab = b
        .tabs
        .get(id)
        .ok_or("One of these tabs is no longer available.")?;
    if is_incognito_space(&tab.space_id)
        || b.windows.get(&tab.window_id).is_some_and(|w| w.incognito)
    {
        return Err("Private tabs cannot be shared as a collection.".into());
    }
    let title = [tab.custom_title.as_deref(), Some(tab.title.as_str())]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty())
        .map_or_else(|| tab.label(), str::to_owned);
    Ok(SharedItem::Link {
        title,
        url: tab.url.clone(),
    })
}

fn folder(
    b: &Browser,
    id: &str,
    seen: &mut std::collections::HashSet<String>,
) -> Result<(String, Vec<SharedItem>), String> {
    let f = b
        .pinned_folders
        .get(id)
        .filter(|_| !seen.contains(id))
        .ok_or("This folder is no longer available.")?;
    if is_incognito_space(&f.space_id) {
        return Err("Private folders cannot be shared.".into());
    }
    seen.insert(id.to_owned());
    let title = if f.name.is_empty() {
        "New Folder".to_owned()
    } else {
        f.name.clone()
    };
    let mut children = Vec::new();
    for entry in b.folder_entries(id) {
        if let Some(child) = entry.strip_prefix("f:") {
            let (title, items) = folder(b, child, seen)?;
            children.push(SharedItem::Folder {
                title,
                children: items,
            });
        } else if entry.starts_with("s:") {
            return Err("One of these tabs is no longer available.".into());
        } else {
            children.push(link(b, entry.get(2..).unwrap_or_default())?);
        }
    }
    Ok((title, children))
}

/// The collection as it is now (collectionSnapshot): titles and addresses only.
pub fn collection_snapshot(
    b: &Browser,
    source: &CollectionSource,
) -> Result<SharedCollection, String> {
    let (kind, title, children) = match source {
        CollectionSource::Folder(id) => {
            let (title, children) = folder(b, id, &mut std::collections::HashSet::new())?;
            (CollectionKind::Folder, title, children)
        }
        CollectionSource::Split(id) => {
            let ids = b
                .splits
                .get(id)
                .map(|s| s.tab_ids.clone())
                .unwrap_or_default();
            if ids.is_empty() {
                return Err("There are no tabs to share.".into());
            }
            let children = ids.iter().map(|t| link(b, t)).collect::<Result<_, _>>()?;
            (
                CollectionKind::Split,
                "Shared Split View".to_owned(),
                children,
            )
        }
        CollectionSource::Selection(ids) => {
            let mut unique: Vec<&String> = Vec::new();
            for id in ids {
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
            if unique.is_empty() {
                return Err("There are no tabs to share.".into());
            }
            let children = unique
                .iter()
                .map(|t| link(b, t))
                .collect::<Result<_, _>>()?;
            (
                CollectionKind::Selection,
                "Shared Tabs".to_owned(),
                children,
            )
        }
    };
    Ok(SharedCollection {
        version: 1,
        kind,
        title,
        children,
    })
}

/// The question before a share link is copied, and the link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharePlan {
    pub url: String,
    pub count: usize,
    pub title: String,
    pub message: String,
    /// What's said once it's copied.
    pub copied: String,
}

pub fn links_word(count: usize) -> &'static str {
    if count == 1 { "link" } else { "links" }
}

/// Share Folder…, Share Split View…, Share Items… (shareCollection): the link and what to ask; why it can't be.
pub fn prepare_share(
    b: &Browser,
    window_id: &str,
    source: &CollectionSource,
) -> Result<SharePlan, String> {
    if b.windows.get(window_id).is_none_or(|w| w.incognito) {
        return Err("Choose a regular Bay window to share this collection.".into());
    }
    let collection = collection_snapshot(b, source)?;
    let url = codec::web_url(&collection).map_err(|e| e.to_string())?;
    let count = codec::link_count(&collection).map_err(|e| e.to_string())?;
    Ok(SharePlan {
        url,
        count,
        title: format!("Share \"{}\"?", collection.title),
        message: format!(
            "Anyone with this link can read these {count} tab titles and addresses. It is a snapshot; later changes are not included. The link contains the collection and cannot be revoked. Large collections may exceed some apps' link limits."
        ),
        copied: format!("{count} {} ready to send.", links_word(count)),
    })
}

/// An app link to a shared collection, which the app opens itself (handleSharedCollectionUrl's test).
pub fn is_shared_collection_url(url: &str) -> bool {
    url.get(..11)
        .is_some_and(|p| p.eq_ignore_ascii_case("bay://share"))
        && url[11..]
            .chars()
            .next()
            .is_none_or(|c| matches!(c, '/' | '?' | '#'))
}

/// Where an opened collection goes (importWindow): the window asked for, else the frontmost regular one.
pub fn import_window(b: &Browser, requested: Option<&str>) -> Option<String> {
    let mut order: Vec<&str> = Vec::new();
    order.extend(requested);
    order.extend(b.ui.focused_window_id.as_deref());
    order.extend(b.ui.focus_order.iter().map(String::as_str));
    order.extend(b.window_order.iter().map(String::as_str));
    order
        .into_iter()
        .find(|id| {
            b.windows
                .get(*id)
                .is_some_and(|w| !w.incognito && !w.is_small())
        })
        .map(str::to_owned)
}

/// The question before an opened link's collection is added, and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    pub window_id: Option<String>,
    pub space_id: Option<String>,
    pub token: String,
    pub collection_title: String,
    pub title: String,
    pub message: String,
}

/// Bay supports folders this deep (checkSharedFolderDepth).
fn check_depth(items: &[SharedItem], depth: usize) -> Result<(), String> {
    if depth > bay_state::store::MAX_FOLDER_DEPTH {
        return Err(format!(
            "Bay supports folders up to {} levels deep.",
            bay_state::store::MAX_FOLDER_DEPTH
        ));
    }
    for item in items {
        if let SharedItem::Folder { children, .. } = item {
            check_depth(children, depth + 1)?;
        }
    }
    Ok(())
}

/// An opened share link read and checked (importCollectionUrl's first half): what to ask. The space is the window's
/// now, kept even if it switches while the question is up.
pub fn prepare_import(
    b: &Browser,
    url: &str,
    requested: Option<&str>,
) -> Result<ImportPlan, String> {
    let window_id = import_window(b, requested);
    let token =
        codec::token_of(url).ok_or("This shared collection link is invalid or incomplete.")?;
    let collection = codec::decode(token).map_err(|e| e.to_string())?;
    check_depth(&collection.children, 1)?;
    let count = codec::link_count(&collection).map_err(|e| e.to_string())?;
    let space_id = window_id
        .as_ref()
        .and_then(|w| b.windows.get(w))
        .map(|w| w.space_id.clone());
    let name = space_id
        .as_ref()
        .and_then(|s| b.spaces.get(s))
        .map(|s| format!(" in \"{}\"", s.name))
        .unwrap_or_default();
    Ok(ImportPlan {
        window_id,
        space_id,
        token: token.to_owned(),
        collection_title: collection.title.clone(),
        title: format!("Add \"{}\" to Bay?", collection.title),
        message: format!(
            "Add {count} {} as a folder{name}. Nested folders are preserved. Websites will load only when you open their tabs.",
            links_word(count)
        ),
    })
}

fn store_items(items: &[SharedItem]) -> Vec<StoreItem> {
    items
        .iter()
        .map(|item| match item {
            SharedItem::Link { title, url } => StoreItem::Link {
                url: url.clone(),
                title: title.clone(),
            },
            SharedItem::Folder { title, children } => StoreItem::Folder {
                title: title.clone(),
                children: store_items(children),
            },
        })
        .collect()
}

/// The collection added once the person agreed (addSharedCollection): in the plan's window, a new one when there
/// was none. The window it went to, which comes forward, and the folder.
pub fn finish_import(b: &mut Browser, plan: &ImportPlan) -> Result<(String, String), String> {
    let collection = codec::decode(&plan.token).map_err(|e| e.to_string())?;
    let window_id = match plan.window_id.clone().filter(|w| b.windows.contains_key(w)) {
        Some(w) => w,
        None => b.create_window(bay_state::store::CreateWindow::default()),
    };
    let space = plan
        .space_id
        .as_deref()
        .filter(|s| b.spaces.contains_key(*s));
    let folder = b
        .import_shared_collection(
            &window_id,
            &collection.title,
            &store_items(&collection.children),
            space,
        )
        .map_err(|e| match e {
            bay_state::store::ShareRefused::TooDeep => format!(
                "Bay supports folders up to {} levels deep.",
                bay_state::store::MAX_FOLDER_DEPTH
            ),
            bay_state::store::ShareRefused::NoRegularWindow => {
                "Choose a regular Bay window to add this folder.".to_owned()
            }
        })?;
    b.set_focused_window(&window_id);
    Ok((window_id, folder))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use bay_state::store::{Clock, CreateWindow, NewTab, TabPatch};

    use super::*;

    fn setup() -> (Browser, String, String, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow {
            url: Some("https://first.example/".into()),
            ..Default::default()
        });
        let a = b.active_tab_id(&w, None).unwrap();
        let second = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://second.example/".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        (b, w, a, second)
    }

    fn titles(c: &SharedCollection) -> Vec<String> {
        c.children
            .iter()
            .map(|i| match i {
                SharedItem::Link { title, .. } | SharedItem::Folder { title, .. } => title.clone(),
            })
            .collect()
    }

    fn urls(c: &SharedCollection) -> Vec<String> {
        c.children
            .iter()
            .filter_map(|i| match i {
                SharedItem::Link { url, .. } => Some(url.clone()),
                SharedItem::Folder { .. } => None,
            })
            .collect()
    }

    #[test]
    fn folder_snapshots_preserve_nested_empty_and_interleaved_entries_through_import() {
        let (mut b, w, a, second) = setup();
        let root = b
            .new_pinned_folder(
                &w,
                &[a.clone(), second.clone()],
                "Research",
                None,
                None,
                None,
            )
            .unwrap();
        b.new_pinned_folder(
            &w,
            std::slice::from_ref(&second),
            "Nested",
            Some(&root),
            None,
            None,
        )
        .unwrap();
        let empty = b
            .new_pinned_folder(&w, &[], "Empty", Some(&root), None, None)
            .unwrap();
        b.move_pinned_folder(&empty, Some(&a), Some(Some(&root)));
        b.update_tab(
            &a,
            TabPatch {
                custom_title: Some(Some("First renamed".into())),
                ..Default::default()
            },
            None,
        );
        let snapshot = collection_snapshot(&b, &CollectionSource::Folder(root)).unwrap();
        assert_eq!(titles(&snapshot), ["Nested", "Empty", "First renamed"]);
        let plan = ImportPlan {
            window_id: Some(w.clone()),
            space_id: None,
            token: codec::encode(&snapshot).unwrap(),
            collection_title: snapshot.title.clone(),
            title: String::new(),
            message: String::new(),
        };
        let (_, imported) = finish_import(&mut b, &plan).unwrap();
        assert_eq!(
            collection_snapshot(&b, &CollectionSource::Folder(imported)).unwrap(),
            snapshot
        );
        let payload = serde_json::to_string(&snapshot).unwrap();
        for secret in [&a, &second, &empty] {
            assert!(!payload.contains(secret.as_str()));
        }
    }

    #[test]
    fn a_selection_shares_once_each_in_its_order() {
        let (b, w, a, second) = setup();
        let source = CollectionSource::Selection(vec![second.clone(), a.clone(), second]);
        let plan = prepare_share(&b, &w, &source).unwrap();
        assert!(plan.message.starts_with("Anyone with this link"));
        assert_eq!(plan.copied, "2 links ready to send.");
        let decoded = codec::decode(codec::token_of(&plan.url).unwrap()).unwrap();
        assert_eq!(
            urls(&decoded),
            ["https://second.example/", "https://first.example/"]
        );
    }

    #[test]
    fn split_snapshots_include_every_pane_in_split_order() {
        let (mut b, _, a, second) = setup();
        let split = b.create_split(&[second, a], "vertical").unwrap();
        let snapshot = collection_snapshot(&b, &CollectionSource::Split(split)).unwrap();
        assert_eq!(snapshot.kind, CollectionKind::Split);
        assert_eq!(
            urls(&snapshot),
            ["https://second.example/", "https://first.example/"]
        );
    }

    #[test]
    fn a_folder_containing_a_split_is_refused_without_flattening_its_panes() {
        let (mut b, w, a, second) = setup();
        let folder = b
            .new_pinned_folder(
                &w,
                &[a.clone(), second.clone()],
                "Research",
                None,
                None,
                None,
            )
            .unwrap();
        b.create_split(&[a, second], "vertical").unwrap();
        assert!(collection_snapshot(&b, &CollectionSource::Folder(folder)).is_err());
    }

    #[test]
    fn private_internal_and_local_only_tabs_never_share() {
        let (mut b, w, a, _) = setup();
        for url in [
            "bay://history",
            "file:///Users/person/secret.txt",
            "http://192.168.1.2/private",
        ] {
            b.tabs.get_mut(&a).unwrap().url = url.into();
            assert!(prepare_share(&b, &w, &CollectionSource::Selection(vec![a.clone()])).is_err());
        }
        let private = b.create_window(CreateWindow {
            incognito: true,
            url: Some("https://secret.example/".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&private, None).unwrap();
        assert!(
            collection_snapshot(&b, &CollectionSource::Selection(vec![tab]))
                .unwrap_err()
                .contains("Private tabs")
        );
    }

    #[test]
    fn a_malformed_link_is_refused_before_anything_changes() {
        let (b, w, ..) = setup();
        assert!(prepare_import(&b, "bay://share/#broken", Some(&w)).is_err());
        assert!(prepare_import(&b, "bay://share/", Some(&w)).is_err());
    }

    #[test]
    fn an_import_asks_for_its_destination_and_keeps_that_space_if_the_window_switches() {
        let (mut b, w, ..) = setup();
        let space = b.windows[&w].space_id.clone();
        let collection = SharedCollection {
            version: 1,
            kind: CollectionKind::Folder,
            title: "Research".into(),
            children: vec![SharedItem::Link {
                title: "Example".into(),
                url: "https://example.com/article".into(),
            }],
        };
        let url = codec::app_url(&codec::encode(&collection).unwrap()).unwrap();
        let plan = prepare_import(&b, &url, Some(&w)).unwrap();
        assert!(plan.message.starts_with("Add 1 link as a folder in \""));
        let other = b.create_space("Other", None, None, None, None);
        b.switch_space(&w, &other);
        let (_, folder) = finish_import(&mut b, &plan).unwrap();
        assert_eq!(b.pinned_folders[&folder].space_id, space);
        assert_eq!(b.pinned_folders[&folder].name, "Research");
    }

    #[test]
    fn only_the_apps_own_share_links_are_caught() {
        assert!(is_shared_collection_url("bay://share/#abc"));
        assert!(is_shared_collection_url("BAY://SHARE"));
        assert!(!is_shared_collection_url("bay://shared"));
        assert!(!is_shared_collection_url(
            "https://baybrowser.in/share/#abc"
        ));
        assert!(!is_shared_collection_url("bay://settings"));
    }
}
