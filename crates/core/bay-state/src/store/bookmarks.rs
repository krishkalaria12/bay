//! Bookmarks (store/bookmarks.ts). They're Chrome's (BookmarkModel): this is the app's tree of them, which the engine
//! side keeps alike. A node's id is its Chrome UUID; each engine profile's two permanent folders are its roots.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::{Browser, keep_last};
use crate::number::JsNumber;

const MAX_BOOKMARK_UNDO: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BookmarkNode {
    #[serde(rename_all = "camelCase")]
    Url {
        id: String,
        parent_id: String,
        title: String,
        url: String,
        favicon: Option<String>,
        added_at: JsNumber,
        /// Its sync record's key when that isn't the id: a bookmark synced before Chrome kept them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sync_key: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Folder {
        id: String,
        parent_id: Option<String>,
        title: String,
        children: Vec<String>,
        added_at: JsNumber,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sync_key: Option<String>,
    },
}

impl BookmarkNode {
    pub fn id(&self) -> &str {
        match self {
            Self::Url { id, .. } | Self::Folder { id, .. } => id,
        }
    }

    pub fn parent_id(&self) -> Option<&str> {
        match self {
            Self::Url { parent_id, .. } => Some(parent_id),
            Self::Folder { parent_id, .. } => parent_id.as_deref(),
        }
    }

    fn set_parent(&mut self, parent: &str) {
        match self {
            Self::Url { parent_id, .. } => *parent_id = parent.to_owned(),
            Self::Folder { parent_id, .. } => *parent_id = Some(parent.to_owned()),
        }
    }

    pub fn children(&self) -> &[String] {
        match self {
            Self::Folder { children, .. } => children,
            Self::Url { .. } => &[],
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder { .. })
    }
}

/// An engine profile's permanent folders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roots {
    pub bar: String,
    pub other: String,
}

type BookmarkUrlIndex = HashMap<String, HashSet<String>>;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Bookmarks {
    pub nodes: IndexMap<String, BookmarkNode>,
    /// Each space's roots: its engine profile's.
    pub roots: IndexMap<String, Roots>,
    /// Monotonic revision bumped on every mutation through `Bookmarks`/`Browser` methods (or `mark_changed`).
    #[serde(skip)]
    rev: u64,
    /// Lazily populated `(rev, space_id -> bookmarked URLs)` cache for O(1) `is_bookmarked`.
    #[serde(skip)]
    url_index: RefCell<Option<(u64, BookmarkUrlIndex)>>,
}

impl Clone for Bookmarks {
    fn clone(&self) -> Self {
        Self {
            nodes: self.nodes.clone(),
            roots: self.roots.clone(),
            rev: self.rev,
            url_index: RefCell::new(None),
        }
    }
}

impl PartialEq for Bookmarks {
    fn eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes && self.roots == other.roots
    }
}

/// A bookmark or folder to add, with what it holds.
#[derive(Clone, Debug, Default)]
pub struct BookmarkDraft {
    pub title: String,
    pub url: Option<String>,
    pub added_at: Option<f64>,
    pub children: Option<Vec<BookmarkDraft>>,
}

/// Removed bookmarks and where they were, to put back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemovedBookmarks {
    pub nodes: Vec<BookmarkNode>,
    /// (id, parent, index)
    pub places: Vec<(String, String, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BookmarkUndo {
    pub id: String,
    pub space_id: String,
    pub removed: RemovedBookmarks,
}

/// An engine profile's permanent folders, as store ids.
pub fn root_ids_for(engine: &str) -> Roots {
    let name = if engine.is_empty() { "default" } else { engine };
    Roots {
        bar: format!("bar@{name}"),
        other: format!("other@{name}"),
    }
}

fn root_folder(id: &str, title: &str) -> BookmarkNode {
    BookmarkNode::Folder {
        id: id.to_owned(),
        parent_id: None,
        title: title.to_owned(),
        children: Vec::new(),
        added_at: JsNumber(0.0),
        sync_key: None,
    }
}

impl Bookmarks {
    /// Builds a bookmark store from parsed nodes and roots (used for legacy migration).
    pub fn from_parts(
        nodes: IndexMap<String, BookmarkNode>,
        roots: IndexMap<String, Roots>,
    ) -> Self {
        Self {
            nodes,
            roots,
            rev: 1,
            url_index: RefCell::new(None),
        }
    }

    /// Revision counter bumped whenever bookmarks change through mutating methods or `mark_changed`.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Marks the tree as modified after direct edits to `nodes` or `roots`.
    pub fn mark_changed(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// The space takes the engine profile's roots, made if they aren't there.
    pub fn engine_roots(&mut self, space_id: &str, engine: &str) -> Roots {
        let roots = root_ids_for(engine);
        let mut changed = false;
        if !self.nodes.contains_key(&roots.bar) {
            self.nodes
                .insert(roots.bar.clone(), root_folder(&roots.bar, "Bookmarks Bar"));
            changed = true;
        }
        if !self.nodes.contains_key(&roots.other) {
            self.nodes.insert(
                roots.other.clone(),
                root_folder(&roots.other, "Other Bookmarks"),
            );
            changed = true;
        }
        if self.roots.get(space_id) != Some(&roots) {
            self.roots.insert(space_id.to_owned(), roots.clone());
            changed = true;
        }
        if changed {
            self.mark_changed();
        }
        roots
    }

    /// The nodes and every node under them, depth first.
    pub fn subtree(&self, ids: &[String]) -> Vec<String> {
        fn walk(b: &Bookmarks, id: &str, out: &mut Vec<String>) {
            let Some(node) = b.nodes.get(id) else {
                return;
            };
            out.push(id.to_owned());
            for child in node.children() {
                walk(b, child, out);
            }
        }
        let mut out = Vec::new();
        for id in ids {
            walk(self, id, &mut out);
        }
        out
    }

    /// The nodes and what they hold go; `space_id`'s roots go too when given.
    pub fn remove_tree(&mut self, ids: &[String], space_id: Option<&str>) {
        let gone: HashSet<String> = self.subtree(ids).into_iter().collect();
        self.nodes.retain(|id, _| !gone.contains(id));
        for node in self.nodes.values_mut() {
            if let BookmarkNode::Folder { children, .. } = node {
                children.retain(|c| !gone.contains(c));
            }
        }
        if let Some(space) = space_id {
            self.roots.shift_remove(space);
        }
        self.mark_changed();
    }

    /// The space's bookmarks by address.
    pub fn by_url(&self, space_id: &str) -> HashMap<&str, Vec<&str>> {
        fn collect<'a>(b: &'a Bookmarks, id: &str, index: &mut HashMap<&'a str, Vec<&'a str>>) {
            let Some(node) = b.nodes.get(id) else {
                return;
            };
            match node {
                BookmarkNode::Url { id, url, .. } => {
                    index.entry(url.as_str()).or_default().push(id.as_str());
                }
                BookmarkNode::Folder { children, .. } => {
                    for child in children {
                        collect(b, child, index);
                    }
                }
            }
        }
        let mut index: HashMap<&str, Vec<&str>> = HashMap::new();
        let Some(roots) = self.roots.get(space_id) else {
            return index;
        };
        collect(self, &roots.bar, &mut index);
        collect(self, &roots.other, &mut index);
        index
    }

    pub fn is_bookmarked(&self, space_id: &str, url: &str) -> bool {
        if url.is_empty() || !self.roots.contains_key(space_id) {
            return false;
        }
        let mut cache = self.url_index.borrow_mut();
        let needs_build = cache.as_ref().is_none_or(|(rev, _)| *rev != self.rev);
        if needs_build {
            fn collect_urls(b: &Bookmarks, id: &str, urls: &mut HashSet<String>) {
                let Some(node) = b.nodes.get(id) else {
                    return;
                };
                match node {
                    BookmarkNode::Url { url, .. } => {
                        urls.insert(url.clone());
                    }
                    BookmarkNode::Folder { children, .. } => {
                        for child in children {
                            collect_urls(b, child, urls);
                        }
                    }
                }
            }
            let mut by_space: HashMap<String, HashSet<String>> =
                HashMap::with_capacity(self.roots.len());
            for (space, roots) in &self.roots {
                let mut urls = HashSet::new();
                collect_urls(self, &roots.bar, &mut urls);
                collect_urls(self, &roots.other, &mut urls);
                by_space.insert(space.clone(), urls);
            }
            *cache = Some((self.rev, by_space));
        }
        cache
            .as_ref()
            .and_then(|(_, by_space)| by_space.get(space_id))
            .is_some_and(|urls| urls.contains(url))
    }

    pub fn folder_children(&self, folder_id: &str) -> Vec<&BookmarkNode> {
        self.nodes
            .get(folder_id)
            .map(|f| {
                f.children()
                    .iter()
                    .filter_map(|id| self.nodes.get(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The folders above the node, nearest first.
    pub fn ancestors(&self, id: &str) -> Vec<&BookmarkNode> {
        let mut out = Vec::new();
        let mut node = self.nodes.get(id);
        for _ in 0..64 {
            let Some(parent) = node
                .and_then(BookmarkNode::parent_id)
                .and_then(|p| self.nodes.get(p))
            else {
                break;
            };
            if !parent.is_folder() {
                break;
            }
            out.push(parent);
            node = Some(parent);
        }
        out
    }

    /// Whether any folder ancestor of `id` (up to 64 levels, matching `ancestors`) is in `set`.
    fn has_ancestor_in(&self, id: &str, set: &HashSet<&str>) -> bool {
        let mut node = self.nodes.get(id);
        for _ in 0..64 {
            let Some(parent) = node
                .and_then(BookmarkNode::parent_id)
                .and_then(|p| self.nodes.get(p))
            else {
                break;
            };
            if !parent.is_folder() {
                break;
            }
            if set.contains(parent.id()) {
                return true;
            }
            node = Some(parent);
        }
        false
    }

    /// Whether `candidate_id` is `ancestor_id` or lies beneath it, in O(depth).
    fn is_same_or_descendant(&self, ancestor_id: &str, candidate_id: &str) -> bool {
        if ancestor_id == candidate_id {
            return true;
        }
        if !self
            .nodes
            .get(ancestor_id)
            .is_some_and(BookmarkNode::is_folder)
        {
            return false;
        }
        let mut cur = self.nodes.get(candidate_id);
        for _ in 0..self.nodes.len() {
            let Some(parent_id) = cur.and_then(BookmarkNode::parent_id) else {
                return false;
            };
            if parent_id == ancestor_id {
                return true;
            }
            let Some(parent) = self.nodes.get(parent_id) else {
                return false;
            };
            if !parent.is_folder() {
                return false;
            }
            cur = Some(parent);
        }
        false
    }

    /// `id` and every folder ancestor above it, in O(depth).
    fn ancestor_set<'a>(&'a self, id: &'a str) -> HashSet<&'a str> {
        let mut set = HashSet::new();
        set.insert(id);
        let mut cur = self.nodes.get(id);
        for _ in 0..self.nodes.len() {
            let Some(parent_id) = cur.and_then(BookmarkNode::parent_id) else {
                break;
            };
            let Some(parent) = self.nodes.get(parent_id) else {
                break;
            };
            if !parent.is_folder() || !set.insert(parent.id()) {
                break;
            }
            cur = Some(parent);
        }
        set
    }

    /// The links in the folder and its folders, in order.
    pub fn folder_links(&self, folder_id: &str) -> Vec<&BookmarkNode> {
        self.folder_children(folder_id)
            .into_iter()
            .flat_map(|n| {
                if n.is_folder() {
                    self.folder_links(n.id())
                } else {
                    vec![n]
                }
            })
            .collect()
    }

    fn insert_child(&mut self, mut node: BookmarkNode, parent_id: &str, index: Option<usize>) {
        let Some(BookmarkNode::Folder { children, .. }) = self.nodes.get_mut(parent_id) else {
            return;
        };
        let id = node.id().to_owned();
        children.retain(|c| *c != id);
        let at = index.unwrap_or(children.len()).min(children.len());
        children.insert(at, id.clone());
        node.set_parent(parent_id);
        self.nodes.insert(id, node);
        self.mark_changed();
    }
}

impl Browser {
    /// The space's bookmark roots, made if it has none.
    pub(crate) fn ensure_roots(&mut self, space_id: &str) -> Roots {
        if let Some(roots) = self.bookmarks.roots.get(space_id) {
            return roots.clone();
        }
        let engine = self.engine_profile(space_id);
        self.bookmarks.engine_roots(space_id, &engine)
    }

    /// A UUID as Chrome makes one (version 4).
    pub(crate) fn new_bookmark_id(&self) -> String {
        let words = [
            self.random_u32(),
            self.random_u32(),
            self.random_u32(),
            self.random_u32(),
        ];
        uuid_from(words)
    }

    pub fn add_bookmark(
        &mut self,
        space_id: &str,
        url: &str,
        title: &str,
        favicon: Option<String>,
        parent_id: Option<&str>,
        index: Option<usize>,
    ) -> String {
        let roots = self.ensure_roots(space_id);
        let parent = parent_id.map_or(roots.bar, str::to_owned);
        let node = BookmarkNode::Url {
            id: self.new_bookmark_id(),
            parent_id: parent.clone(),
            title: title.to_owned(),
            url: url.to_owned(),
            favicon,
            added_at: JsNumber(self.now()),
            sync_key: None,
        };
        let id = node.id().to_owned();
        self.bookmarks.insert_child(node, &parent, index);
        id
    }

    pub fn add_bookmark_folder(
        &mut self,
        space_id: &str,
        title: &str,
        parent_id: Option<&str>,
        index: Option<usize>,
    ) -> String {
        let roots = self.ensure_roots(space_id);
        let parent = parent_id.map_or(roots.bar, str::to_owned);
        let node = BookmarkNode::Folder {
            id: self.new_bookmark_id(),
            parent_id: Some(parent.clone()),
            title: title.to_owned(),
            children: Vec::new(),
            added_at: JsNumber(self.now()),
            sync_key: None,
        };
        let id = node.id().to_owned();
        self.bookmarks.insert_child(node, &parent, index);
        id
    }

    /// A link takes every field given; a folder only its title.
    pub fn update_bookmark(
        &mut self,
        id: &str,
        title: Option<String>,
        new_url: Option<String>,
        new_favicon: Option<Option<String>>,
    ) {
        match self.bookmarks.nodes.get_mut(id) {
            Some(BookmarkNode::Url {
                title: t,
                url,
                favicon,
                ..
            }) => {
                if let Some(title) = title {
                    *t = title;
                }
                if let Some(new_url) = new_url {
                    *url = new_url;
                }
                if let Some(new_favicon) = new_favicon {
                    *favicon = new_favicon;
                }
            }
            Some(BookmarkNode::Folder { title: t, .. }) => {
                if let Some(title) = title {
                    *t = title;
                }
            }
            None => return,
        }
        self.bookmarks.mark_changed();
    }

    pub fn move_bookmark(&mut self, id: &str, parent_id: &str, index: Option<usize>) -> bool {
        if !self
            .bookmarks
            .nodes
            .get(parent_id)
            .is_some_and(BookmarkNode::is_folder)
        {
            return false;
        }
        let Some(old_parent) = self
            .bookmarks
            .nodes
            .get(id)
            .and_then(BookmarkNode::parent_id)
            .map(str::to_owned)
        else {
            return false;
        };
        if self.bookmarks.is_same_or_descendant(id, parent_id) {
            return false;
        }
        if old_parent != parent_id
            && let Some(BookmarkNode::Folder { children, .. }) =
                self.bookmarks.nodes.get_mut(&old_parent)
        {
            children.retain(|c| c != id);
        }
        if let Some(BookmarkNode::Folder { children, .. }) = self.bookmarks.nodes.get_mut(parent_id)
        {
            children.retain(|c| c != id);
            let at = index.unwrap_or(children.len()).min(children.len());
            children.insert(at, id.to_owned());
        }
        if let Some(node) = self.bookmarks.nodes.get_mut(id) {
            node.set_parent(parent_id);
        }
        self.bookmarks.mark_changed();
        true
    }

    /// Moves every eligible bookmark in `ids` into `parent_id` in order, placed before `before_id`
    /// (or at the end when `before_id` is `None` or not among `parent_id`'s remaining children).
    /// Returns whether any bookmark moved.
    pub fn move_bookmarks_before(
        &mut self,
        ids: &[String],
        parent_id: &str,
        before_id: Option<&str>,
    ) -> bool {
        if ids.is_empty()
            || !self
                .bookmarks
                .nodes
                .get(parent_id)
                .is_some_and(BookmarkNode::is_folder)
        {
            return false;
        }
        let (movable, old_parents) = {
            let forbidden = self.bookmarks.ancestor_set(parent_id);
            let mut seen: HashSet<&str> = HashSet::with_capacity(ids.len());
            let mut movable: Vec<String> = Vec::with_capacity(ids.len());
            let mut old_parents: HashSet<String> = HashSet::new();
            // Keep the last occurrence of any duplicate id to match sequential `move_bookmark`.
            for id in ids.iter().rev() {
                if forbidden.contains(id.as_str()) {
                    continue;
                }
                let Some(old_parent) = self
                    .bookmarks
                    .nodes
                    .get(id)
                    .and_then(BookmarkNode::parent_id)
                else {
                    continue;
                };
                if seen.insert(id.as_str()) {
                    if old_parent != parent_id {
                        old_parents.insert(old_parent.to_owned());
                    }
                    movable.push(id.clone());
                }
            }
            movable.reverse();
            (movable, old_parents)
        };
        if movable.is_empty() {
            return false;
        }
        let moving_set: HashSet<&str> = movable.iter().map(String::as_str).collect();
        for old_parent in &old_parents {
            if let Some(BookmarkNode::Folder { children, .. }) =
                self.bookmarks.nodes.get_mut(old_parent)
            {
                children.retain(|c| !moving_set.contains(c.as_str()));
            }
        }
        if let Some(BookmarkNode::Folder { children, .. }) = self.bookmarks.nodes.get_mut(parent_id)
        {
            children.retain(|c| !moving_set.contains(c.as_str()));
            let at = before_id
                .and_then(|anchor| children.iter().position(|c| c == anchor))
                .unwrap_or(children.len());
            children.splice(at..at, movable.iter().cloned());
        }
        drop(moving_set);
        for id in &movable {
            if let Some(node) = self.bookmarks.nodes.get_mut(id) {
                node.set_parent(parent_id);
            }
        }
        self.bookmarks.mark_changed();
        true
    }

    pub fn remove_bookmark(&mut self, id: &str) {
        if self
            .bookmarks
            .nodes
            .get(id)
            .is_some_and(|n| n.parent_id().is_some())
        {
            self.bookmarks.remove_tree(&[id.to_owned()], None);
        }
    }

    /// Adds the drafts and what they hold under `parent_id` (the bar by default); their ids.
    pub fn add_bookmark_tree(
        &mut self,
        space_id: &str,
        drafts: &[BookmarkDraft],
        parent_id: Option<&str>,
        index: Option<usize>,
    ) -> Vec<String> {
        let roots = self.ensure_roots(space_id);
        let target = parent_id
            .filter(|p| {
                self.bookmarks
                    .nodes
                    .get(*p)
                    .is_some_and(BookmarkNode::is_folder)
            })
            .map_or(roots.bar, str::to_owned);
        let ids: Vec<String> = drafts
            .iter()
            .map(|d| self.build_bookmark(d, &target))
            .collect();
        if let Some(BookmarkNode::Folder { children, .. }) = self.bookmarks.nodes.get_mut(&target) {
            let at = index.unwrap_or(children.len()).min(children.len());
            children.splice(at..at, ids.iter().cloned());
        }
        if !ids.is_empty() {
            self.bookmarks.mark_changed();
        }
        ids
    }

    fn build_bookmark(&mut self, d: &BookmarkDraft, parent: &str) -> String {
        let id = self.new_bookmark_id();
        let added_at = JsNumber(d.added_at.unwrap_or_else(|| self.now()));
        match (&d.url, &d.children) {
            (Some(url), None) => {
                self.bookmarks.nodes.insert(
                    id.clone(),
                    BookmarkNode::Url {
                        id: id.clone(),
                        parent_id: parent.to_owned(),
                        title: d.title.clone(),
                        url: url.clone(),
                        favicon: None,
                        added_at,
                        sync_key: None,
                    },
                );
            }
            _ => {
                self.bookmarks.nodes.insert(
                    id.clone(),
                    BookmarkNode::Folder {
                        id: id.clone(),
                        parent_id: Some(parent.to_owned()),
                        title: d.title.clone(),
                        children: Vec::new(),
                        added_at,
                        sync_key: None,
                    },
                );
                let children: Vec<String> = d
                    .children
                    .iter()
                    .flatten()
                    .map(|c| self.build_bookmark(c, &id))
                    .collect();
                if let Some(BookmarkNode::Folder { children: kids, .. }) =
                    self.bookmarks.nodes.get_mut(&id)
                {
                    *kids = children;
                }
            }
        }
        id
    }

    /// Removes the bookmarks (not the roots); what went and where, to put back.
    pub fn remove_bookmarks(&mut self, ids: &[String]) -> RemovedBookmarks {
        let (places, subtree_ids, affected_parents) = {
            let b = &self.bookmarks;
            let mut removable_set: HashSet<&str> = HashSet::with_capacity(ids.len());
            let mut removable: Vec<(&str, &str)> = Vec::with_capacity(ids.len());
            let mut any_folder = false;
            for id in ids {
                if let Some(node) = b.nodes.get(id)
                    && let Some(parent_id) = node.parent_id()
                    && removable_set.insert(id.as_str())
                {
                    if node.is_folder() {
                        any_folder = true;
                    }
                    removable.push((id.as_str(), parent_id));
                }
            }
            if removable.is_empty() {
                return RemovedBookmarks::default();
            }
            let tops: Vec<(&str, &str)> = if any_folder {
                removable
                    .into_iter()
                    .filter(|(id, _)| !b.has_ancestor_in(id, &removable_set))
                    .collect()
            } else {
                removable
            };
            let mut count_by_parent: IndexMap<&str, usize> = IndexMap::new();
            for &(_, parent) in &tops {
                *count_by_parent.entry(parent).or_default() += 1;
            }
            let top_set_owned;
            let top_set: &HashSet<&str> = if any_folder {
                top_set_owned = tops.iter().map(|&(id, _)| id).collect();
                &top_set_owned
            } else {
                &removable_set
            };
            let mut index_of: HashMap<&str, usize> = HashMap::with_capacity(tops.len());
            for (&parent_id, &expected) in &count_by_parent {
                if let Some(parent) = b.nodes.get(parent_id) {
                    let mut found = 0usize;
                    for (idx, child) in parent.children().iter().enumerate() {
                        if top_set.contains(child.as_str())
                            && let std::collections::hash_map::Entry::Vacant(slot) =
                                index_of.entry(child.as_str())
                        {
                            slot.insert(idx);
                            found += 1;
                            if found == expected {
                                break;
                            }
                        }
                    }
                }
            }
            let places: Vec<(String, String, usize)> = tops
                .iter()
                .map(|&(id, parent)| {
                    let index = index_of.get(id).copied().unwrap_or(0);
                    (id.to_owned(), parent.to_owned(), index)
                })
                .collect();
            let subtree_ids: Vec<String> = if any_folder {
                let top_owned: Vec<String> = tops.iter().map(|&(id, _)| id.to_owned()).collect();
                b.subtree(&top_owned)
            } else {
                Vec::new()
            };
            let affected_parents: Vec<String> =
                count_by_parent.keys().map(|&p| p.to_owned()).collect();
            (places, subtree_ids, affected_parents)
        };
        let top_set: HashSet<&str> = places.iter().map(|(id, _, _)| id.as_str()).collect();
        for parent_id in &affected_parents {
            if let Some(BookmarkNode::Folder { children, .. }) =
                self.bookmarks.nodes.get_mut(parent_id)
            {
                children.retain(|c| !top_set.contains(c.as_str()));
            }
        }
        drop(top_set);

        let subtree_len = if subtree_ids.is_empty() {
            places.len()
        } else {
            subtree_ids.len()
        };
        let nodes = if subtree_len == 1 {
            let only_id = if subtree_ids.is_empty() {
                places[0].0.as_str()
            } else {
                subtree_ids[0].as_str()
            };
            self.bookmarks
                .nodes
                .shift_remove(only_id)
                .into_iter()
                .collect()
        } else {
            let mut slot_of: HashMap<&str, usize> = HashMap::with_capacity(subtree_len);
            if subtree_ids.is_empty() {
                for (i, (id, _, _)) in places.iter().enumerate() {
                    slot_of.insert(id.as_str(), i);
                }
            } else {
                for (i, id) in subtree_ids.iter().enumerate() {
                    slot_of.entry(id.as_str()).or_insert(i);
                }
            }
            let old_nodes = std::mem::take(&mut self.bookmarks.nodes);
            let mut kept = IndexMap::with_capacity(old_nodes.len().saturating_sub(slot_of.len()));
            let mut removed_nodes: Vec<Option<BookmarkNode>> = vec![None; subtree_len];
            for (id, node) in old_nodes {
                if let Some(&slot) = slot_of.get(id.as_str()) {
                    removed_nodes[slot] = Some(node);
                } else {
                    kept.insert(id, node);
                }
            }
            self.bookmarks.nodes = kept;
            removed_nodes.into_iter().flatten().collect()
        };
        self.bookmarks.mark_changed();
        RemovedBookmarks { nodes, places }
    }

    pub fn restore_bookmarks(&mut self, removed: &RemovedBookmarks) {
        self.bookmarks.nodes.reserve(removed.nodes.len());
        for n in &removed.nodes {
            self.bookmarks.nodes.insert(n.id().to_owned(), n.clone());
        }
        let mut by_parent: IndexMap<&str, Vec<(&str, usize)>> = IndexMap::new();
        for (id, parent, index) in &removed.places {
            by_parent
                .entry(parent.as_str())
                .or_default()
                .push((id.as_str(), *index));
        }
        let mut orphans: Vec<&str> = Vec::new();
        for (parent, mut entries) in by_parent {
            entries.sort_by_key(|(_, index)| *index);
            match self.bookmarks.nodes.get_mut(parent) {
                Some(BookmarkNode::Folder { children, .. }) => {
                    let strictly_increasing = entries.windows(2).all(|w| w[0].1 < w[1].1);
                    let mut entry_ids: HashSet<&str> = HashSet::with_capacity(entries.len());
                    let all_unique = entries.iter().all(|(id, _)| entry_ids.insert(*id));
                    let disjoint =
                        all_unique && children.iter().all(|c| !entry_ids.contains(c.as_str()));
                    if strictly_increasing && disjoint {
                        let existing = std::mem::take(children);
                        let mut merged = Vec::with_capacity(existing.len() + entries.len());
                        let mut existing_iter = existing.into_iter();
                        for (id, idx) in entries {
                            while merged.len() < idx {
                                let Some(next) = existing_iter.next() else {
                                    break;
                                };
                                merged.push(next);
                            }
                            merged.push(id.to_owned());
                        }
                        merged.extend(existing_iter);
                        *children = merged;
                    } else {
                        for (id, index) in entries {
                            children.retain(|c| c != id);
                            let at = index.min(children.len());
                            children.insert(at, id.to_owned());
                        }
                    }
                }
                _ => {
                    orphans.extend(entries.into_iter().map(|(id, _)| id));
                }
            }
        }
        if !orphans.is_empty() {
            let orphan_set: HashSet<&str> = orphans.into_iter().collect();
            self.bookmarks
                .nodes
                .retain(|id, _| !orphan_set.contains(id.as_str()));
        }
        if !removed.nodes.is_empty() || !removed.places.is_empty() {
            self.bookmarks.mark_changed();
        }
    }

    /// Removes the bookmarks and keeps them for Undo; the entry's id, or None when nothing was removed.
    pub fn remove_bookmarks_with_undo(&mut self, space_id: &str, ids: &[String]) -> Option<String> {
        let removed = self.remove_bookmarks(ids);
        if removed.places.is_empty() {
            return None;
        }
        let id = self.new_id("bu");
        self.bookmark_undo.push(BookmarkUndo {
            id: id.clone(),
            space_id: space_id.to_owned(),
            removed,
        });
        keep_last(&mut self.bookmark_undo, MAX_BOOKMARK_UNDO);
        Some(id)
    }

    pub fn restore_removed_bookmarks(&mut self, undo_id: &str) {
        let Some(at) = self.bookmark_undo.iter().position(|u| u.id == undo_id) else {
            return;
        };
        let entry = self.bookmark_undo.remove(at);
        self.restore_bookmarks(&entry.removed);
    }

    /// Bookmarks the page, or removes its bookmarks; whether it's bookmarked now.
    pub fn toggle_bookmark(
        &mut self,
        space_id: &str,
        url: &str,
        title: &str,
        favicon: Option<String>,
    ) -> bool {
        if url.is_empty() {
            return false;
        }
        let existing: Vec<String> = self
            .bookmarks
            .by_url(space_id)
            .get(url)
            .map(|ids| ids.iter().map(|id| (*id).to_owned()).collect())
            .unwrap_or_default();
        if !existing.is_empty() {
            self.bookmarks.remove_tree(&existing, None);
            return false;
        }
        self.add_bookmark(space_id, url, title, favicon, None, None);
        true
    }
}

/// Whether an id is a UUID as Chrome writes one.
pub fn is_bookmark_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The UUID a bookmark saved before Chrome kept them gets, from its old id ("bm-…"), which stays its sync key: the same
/// on every device, so a synced record keyed by the old id names one bookmark. A UUID stays as it is.
pub fn bookmark_uuid_for(id: &str) -> String {
    if is_bookmark_uuid(id) {
        return id.to_owned();
    }
    const A: u32 = 597_399_067;
    const B: u32 = 2_869_860_233;
    const C: u32 = 951_274_213;
    const D: u32 = 2_716_044_179;
    let [mut h1, mut h2, mut h3, mut h4] = [
        1_779_033_703u32,
        3_144_134_277,
        1_013_904_242,
        2_773_480_762,
    ];
    for unit in format!("bay-bookmark:{id}").encode_utf16() {
        let k = u32::from(unit);
        h1 = h2 ^ (h1 ^ k).wrapping_mul(A);
        h2 = h3 ^ (h2 ^ k).wrapping_mul(B);
        h3 = h4 ^ (h3 ^ k).wrapping_mul(C);
        h4 = h1 ^ (h4 ^ k).wrapping_mul(D);
    }
    h1 = (h3 ^ (h1 >> 18)).wrapping_mul(A);
    h2 = (h4 ^ (h2 >> 22)).wrapping_mul(B);
    h3 = (h1 ^ (h3 >> 17)).wrapping_mul(C);
    h4 = (h2 ^ (h4 >> 19)).wrapping_mul(D);
    h1 ^= h2 ^ h3 ^ h4;
    h2 ^= h1;
    h3 ^= h1;
    h4 ^= h1;
    uuid_from([h1, h2, h3, h4])
}

fn uuid_from(words: [u32; 4]) -> String {
    let hex: String = words.iter().map(|w| format!("{w:08x}")).collect();
    // Version 4, variant 10xx: what Chrome generates.
    let variant = (u8::from_str_radix(&hex[16..17], 16).unwrap_or(0) & 0x3) | 0x8;
    format!(
        "{}-{}-4{}-{variant:x}{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}
