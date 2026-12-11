//! A space's bookmarks (adapters.ts bookmarksAdapter), one record a bookmark or folder. A record's key is its sync key:
//! Chrome's UUID, or for a bookmark synced before Chrome kept them its old id (kept on Chrome's node), so every device
//! names it alike. A key that isn't a UUID becomes the node `bookmark_uuid_for` gives, on every device.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bay_core::sync::order::assign_positions;
use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::JsNumber;
use bay_state::store::{
    BookmarkNode, Bookmarks, Roots, bookmark_uuid_for, is_bookmark_uuid, root_ids_for,
};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::valid_position;
use crate::host::{Host, on_store};

/// A bookmark as the chain has it: "u" or "f", its parent's key ("bar" and "other" for the roots), title, address, when
/// it was added, and its place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    k: String,
    p: String,
    t: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    u: Option<String>,
    a: JsNumber,
    pos: String,
}

impl Record {
    fn of(value: &Value) -> Option<Self> {
        let record: Self = serde_json::from_value(value.clone()).ok()?;
        (matches!(record.k.as_str(), "u" | "f")
            && (record.k != "u" || record.u.is_some())
            && valid_position(&record.pos))
        .then_some(record)
    }
}

pub struct BookmarksAdapter {
    host: Arc<dyn Host>,
    space: String,
    /// The tree as last read, and the space's engine profile.
    read: Option<(Bookmarks, String)>,
}

impl BookmarksAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self {
            host,
            space: space.to_owned(),
            read: None,
        }
    }
}

/// A node's record key. An old key names this node only if it maps to it (a copy of a bookmark carries its original's
/// key along).
fn key_of<'a>(b: &'a Bookmarks, roots: &Roots, id: &'a str) -> &'a str {
    if id == roots.bar {
        return "bar";
    }
    if id == roots.other {
        return "other";
    }
    let key = match b.nodes.get(id) {
        Some(BookmarkNode::Url { sync_key, .. } | BookmarkNode::Folder { sync_key, .. }) => {
            sync_key.as_deref()
        }
        None => None,
    };
    key.filter(|key| !key.is_empty() && bookmark_uuid_for(key) == id)
        .unwrap_or(id)
}

/// The tree's records, each keeping its place where it can.
fn records(
    b: &Bookmarks,
    roots: &Roots,
    base: &dyn Fn(&str) -> Option<Value>,
) -> IndexMap<String, Value> {
    let mut values = IndexMap::new();
    let mut seen = HashSet::new();
    // Depth first, as the React Native app walks: a folder's children, then each child folder's.
    let mut waiting = vec![roots.other.clone(), roots.bar.clone()];
    while let Some(folder) = waiting.pop() {
        if !b.nodes.get(&folder).is_some_and(BookmarkNode::is_folder)
            || !seen.insert(folder.clone())
        {
            continue;
        }
        let parent = key_of(b, roots, &folder);
        let children = b.folder_children(&folder);
        let keys: Vec<String> = children
            .iter()
            .map(|node| format!("bm:{}", key_of(b, roots, node.id())))
            .collect();
        let known: Vec<Option<String>> = keys
            .iter()
            .map(|key| {
                base(key)
                    .as_ref()
                    .and_then(Record::of)
                    .filter(|record| record.p == parent && valid_position(&record.pos))
                    .map(|record| record.pos)
            })
            .collect();
        let places = assign_positions(&known);
        for ((node, key), pos) in children.iter().zip(keys).zip(places) {
            let (title, url, added_at) = match node {
                BookmarkNode::Url {
                    title,
                    url,
                    added_at,
                    ..
                } => (title, Some(url.clone()), *added_at),
                BookmarkNode::Folder {
                    title, added_at, ..
                } => (title, None, *added_at),
            };
            let record = Record {
                k: if url.is_some() { "u" } else { "f" }.to_owned(),
                p: parent.to_owned(),
                t: title.clone(),
                u: url,
                a: added_at,
                pos,
            };
            values.insert(key, json!(record));
        }
        waiting.extend(children.iter().rev().map(|node| node.id().to_owned()));
    }
    values
}

/// The tree with the space's bookmarks the chain's. A bookmark in a folder that's gone, or in a circle of folders moved
/// into each other on two devices, goes to Other Bookmarks.
fn merged(b: &Bookmarks, roots: &Roots, visible: &IndexMap<String, Value>) -> Bookmarks {
    // By node id; a key that isn't a UUID names the node `bookmark_uuid_for` gives it.
    let mut values: IndexMap<String, (String, Record)> = IndexMap::new();
    for (key, value) in visible {
        let key = key.strip_prefix("bm:").unwrap_or(key);
        if let Some(record) = Record::of(value) {
            values.insert(bookmark_uuid_for(key), (key.to_owned(), record));
        }
    }
    let mut parent_of: HashMap<String, String> = values
        .iter()
        .map(|(id, (_, record))| {
            let parent = match record.p.as_str() {
                "bar" => roots.bar.clone(),
                "other" => roots.other.clone(),
                key => Some(bookmark_uuid_for(key))
                    .filter(|parent| values.get(parent).is_some_and(|(_, p)| p.k == "f"))
                    .unwrap_or_else(|| roots.other.clone()),
            };
            (id.clone(), parent)
        })
        .collect();
    let mut ids: Vec<&String> = values.keys().collect();
    ids.sort();
    for id in ids {
        let mut seen = HashSet::from([id.clone()]);
        let mut at = parent_of[id].clone();
        while let Some(next) = parent_of.get(&at).cloned() {
            if !seen.insert(at) {
                parent_of.insert(id.clone(), roots.other.clone());
                break;
            }
            at = next;
        }
    }

    let mut children: HashMap<&String, Vec<&String>> = HashMap::new();
    for id in values.keys() {
        children.entry(&parent_of[id]).or_default().push(id);
    }
    for ids in children.values_mut() {
        ids.sort_by(|a, b| {
            let (a, b) = (&values[*a], &values[*b]);
            a.1.pos.cmp(&b.1.pos).then_with(|| a.0.cmp(&b.0))
        });
    }
    let children_of = |id: &String| -> Vec<String> {
        children
            .get(id)
            .map(|ids| ids.iter().map(|id| (*id).clone()).collect())
            .unwrap_or_default()
    };

    let gone: HashSet<String> = b
        .subtree(&[roots.bar.clone(), roots.other.clone()])
        .into_iter()
        .filter(|id| *id != roots.bar && *id != roots.other)
        .collect();
    let mut nodes = b.nodes.clone();
    nodes.retain(|id, _| !gone.contains(id));
    for (id, (key, record)) in &values {
        let sync_key = (!is_bookmark_uuid(key)).then(|| key.clone());
        let parent = parent_of[id].clone();
        let node = if record.k == "u" {
            BookmarkNode::Url {
                id: id.clone(),
                parent_id: parent,
                title: record.t.clone(),
                url: record.u.clone().unwrap_or_default(),
                favicon: match b.nodes.get(id) {
                    Some(BookmarkNode::Url { favicon, .. }) => favicon.clone(),
                    _ => None,
                },
                added_at: record.a,
                sync_key,
            }
        } else {
            BookmarkNode::Folder {
                id: id.clone(),
                parent_id: Some(parent),
                title: record.t.clone(),
                children: children_of(id),
                added_at: record.a,
                sync_key,
            }
        };
        nodes.insert(id.clone(), node);
    }
    for root in [&roots.bar, &roots.other] {
        if let Some(BookmarkNode::Folder { children, .. }) = nodes.get_mut(root) {
            *children = children_of(root);
        }
    }
    Bookmarks::from_parts(nodes, b.roots.clone())
}

impl Adapter for BookmarksAdapter {
    fn prefix(&self) -> &str {
        "bm:"
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let space = self.space.clone();
        // Before the tree is read from Chrome it's empty, which would read as every bookmark deleted.
        self.read = on_store(&self.host, move |b| {
            b.bookmarks_ready
                .contains(&space)
                .then(|| (b.bookmarks.clone(), b.engine_profile(&space)))
        })?;
        let (b, _) = self.read.as_ref()?;
        Some(Extraction {
            values: b
                .roots
                .get(&self.space)
                .map(|roots| records(b, roots, base))
                .unwrap_or_default(),
            ignore: None,
        })
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        if visible
            .iter()
            .any(|(key, value)| key.starts_with("bm:") && Record::of(value).is_none())
        {
            return false;
        }
        let Some((read, engine)) = self.read.take() else {
            return false;
        };
        let mut tree = read.clone();
        let roots = match tree.roots.get(&self.space) {
            Some(roots) => roots.clone(),
            None => {
                tree.engine_roots(&self.space, &engine);
                root_ids_for(&engine)
            }
        };
        let next = merged(&tree, &roots, visible);
        on_store(&self.host, move |b| {
            let same = b.bookmarks == read;
            if same {
                b.bookmarks = next;
            }
            same
        })
        .unwrap_or(false)
    }
}
