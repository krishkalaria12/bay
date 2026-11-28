//! Shared folders (store/sharedCollections.ts): a shared collection added to a space as pinned folders of saved
//! links, and a shared folder's links kept up to date. The links come in unloaded: opening a folder doesn't load
//! every site. The share-link codec (@bay/core sharedCollection.ts, LZ-compressed JSON) is the sharing feature's.

use super::groups::order_sections;
use super::model::{TabList, is_incognito_space};
use super::{Browser, MAX_FOLDER_DEPTH, TabLive};
use crate::model::{PinnedFolder, TabSnapshot};
use crate::number::JsNumber;

/// A shared link or folder.
#[derive(Clone, Debug, PartialEq)]
pub enum SharedItem {
    Link {
        url: String,
        title: String,
    },
    Folder {
        title: String,
        children: Vec<SharedItem>,
    },
}

/// What a shared folder's directory changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedLinkChanges {
    pub add: Vec<(String, String)>,
    pub remove: Vec<String>,
    /// (tab, address, title)
    pub update: Vec<(String, String, String)>,
}

/// Why a collection can't be added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareRefused {
    TooDeep,
    NoRegularWindow,
}

fn too_deep(items: &[SharedItem], depth: usize) -> bool {
    depth > MAX_FOLDER_DEPTH
        || items.iter().any(|item| matches!(item, SharedItem::Folder { children, .. } if too_deep(children, depth + 1)))
}

impl Browser {
    fn saved_link(
        &mut self,
        window_id: &str,
        space_id: &str,
        url: &str,
        title: &str,
        custom_title: Option<String>,
        folder_id: &str,
    ) -> String {
        let snapshot = TabSnapshot {
            url: url.to_owned(),
            title: title.to_owned(),
            favicon: None,
            pinned: false,
            muted: false,
            zoom: JsNumber(1.0),
            custom_title,
            custom_icon: None,
            space_id: space_id.to_owned(),
            pinned_url: Some(Some(url.to_owned())),
            pinned_row: Some(true),
            engine: None,
            engine_pick: None,
            extra: Default::default(),
        };
        let mut tab = self.make_tab(window_id, space_id, url, Some(&snapshot), false);
        tab.folder_id = Some(folder_id.to_owned());
        tab.navigation = None;
        tab.unloaded = Some(true);
        let id = tab.id.clone();
        self.tabs.insert(id.clone(), tab);
        self.live.insert(id.clone(), TabLive::default());
        id
    }

    fn add_shared_folder(
        &mut self,
        window_id: &str,
        space_id: &str,
        title: &str,
        children: &[SharedItem],
        parent: Option<&str>,
        added: &mut Vec<String>,
    ) -> String {
        let id = self.new_id("pf");
        let folder = PinnedFolder {
            id: id.clone(),
            parent_id: parent.map(str::to_owned),
            before_id: None,
            space_id: space_id.to_owned(),
            name: title.to_owned(),
            icon: None,
            collapsed: false,
            created_at: JsNumber(self.now()),
            extra: Default::default(),
        };
        self.pinned_folders.insert(id.clone(), folder);
        let entries: Vec<String> = children
            .iter()
            .map(|item| match item {
                SharedItem::Folder { title, children } => {
                    self.add_shared_folder(window_id, space_id, title, children, Some(&id), added)
                }
                SharedItem::Link { url, title } => {
                    let tab = self.saved_link(
                        window_id,
                        space_id,
                        url,
                        title,
                        (!title.is_empty()).then(|| title.clone()),
                        &id,
                    );
                    added.push(tab.clone());
                    tab
                }
            })
            .collect();
        // An empty folder needs an anchor to keep its place among its parent's rows.
        for pair in entries.windows(2) {
            if let Some(f) = self.pinned_folders.get_mut(&pair[0]) {
                f.before_id = Some(pair[1].clone());
            }
        }
        id
    }

    /// Adds the collection to the window's space (or `space_id`) as a pinned folder; its id.
    pub fn import_shared_collection(
        &mut self,
        window_id: &str,
        title: &str,
        children: &[SharedItem],
        space_id: Option<&str>,
    ) -> Result<String, ShareRefused> {
        if too_deep(children, 1) {
            return Err(ShareRefused::TooDeep);
        }
        let w = self
            .windows
            .get(window_id)
            .ok_or(ShareRefused::NoRegularWindow)?;
        let space = space_id.map_or_else(|| w.space_id.clone(), str::to_owned);
        if w.incognito
            || w.is_small()
            || is_incognito_space(&space)
            || !self.spaces.contains_key(&space)
        {
            return Err(ShareRefused::NoRegularWindow);
        }
        let mut added = Vec::new();
        let root = self.add_shared_folder(window_id, &space, title, children, None, &mut added);
        let key = self.space_list_key(&space);
        let mut ids = self.list_ids(&key).to_vec();
        ids.extend(added);
        let tab_ids = order_sections(&ids, &self.tabs, &self.groups, &self.pinned_folders);
        self.set_list(TabList { key, tab_ids });
        Ok(root)
    }

    /// A shared folder's directory changed: its links come in as pinned rows that don't load, go, or take a new
    /// address (an open page keeps showing what it shows). The added tabs' ids; none if the folder is gone.
    pub fn apply_shared_links(
        &mut self,
        folder_id: &str,
        changes: SharedLinkChanges,
    ) -> Vec<String> {
        let Some(folder) = self.pinned_folders.get(folder_id).cloned() else {
            return Vec::new();
        };
        let regular = |b: &Self, id: &String| b.windows.get(id).is_some_and(|w| !w.incognito);
        let window_id = self
            .window_order
            .iter()
            .find(|id| regular(self, id) && self.windows[*id].space_id == folder.space_id)
            .or_else(|| self.window_order.iter().find(|id| regular(self, id)))
            .cloned();
        let Some(window_id) = window_id else {
            return Vec::new();
        };
        let gone: Vec<String> = changes
            .remove
            .iter()
            .filter(|id| {
                self.tabs
                    .get(*id)
                    .is_some_and(|t| t.folder_id.as_deref() == Some(folder_id))
            })
            .cloned()
            .collect();
        self.remove_tabs(&gone, false);
        for (tab_id, url, title) in &changes.update {
            if let Some(t) = self
                .tabs
                .get_mut(tab_id)
                .filter(|t| t.folder_id.as_deref() == Some(folder_id))
            {
                t.pinned_url = Some(url.clone());
                t.custom_title = Some(title.clone());
                if t.is_unloaded() {
                    t.url.clone_from(url);
                }
            }
        }
        let added: Vec<String> = changes
            .add
            .iter()
            .map(|(url, title)| {
                self.saved_link(
                    &window_id,
                    &folder.space_id,
                    url,
                    title,
                    Some(title.clone()),
                    folder_id,
                )
            })
            .collect();
        let key = self.space_list_key(&folder.space_id);
        let mut ids = self.list_ids(&key).to_vec();
        ids.extend(added.iter().cloned());
        let tab_ids = order_sections(&ids, &self.tabs, &self.groups, &self.pinned_folders);
        self.set_list(TabList { key, tab_ids });
        added
    }
}
