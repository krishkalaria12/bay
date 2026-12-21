//! A space's bookmarks (adapters.ts bookmarksAdapter), one record a bookmark or folder.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bay_core::sync::scope::{Adapter, Extraction};
use bay_state::JsNumber;
use bay_state::store::{
    BookmarkNode, Bookmarks, Roots, bookmark_uuid_for, is_bookmark_uuid, root_ids_for,
};
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{apply_if_unchanged, extraction, from_val, positions_for, valid_position};
use crate::host::{Host, on_store};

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
        from_val::<Self>(value).filter(|r| {
            matches!(r.k.as_str(), "u" | "f")
                && (r.k != "u" || r.u.is_some())
                && valid_position(&r.pos)
        })
    }
}

pub struct BookmarksAdapter {
    host: Arc<dyn Host>,
    space: String,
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

fn key_of<'a>(b: &'a Bookmarks, roots: &Roots, id: &'a str) -> &'a str {
    if id == roots.bar {
        return "bar";
    }
    if id == roots.other {
        return "other";
    }
    match b.nodes.get(id) {
        Some(BookmarkNode::Url { sync_key, .. } | BookmarkNode::Folder { sync_key, .. }) => {
            sync_key.as_deref()
        }
        None => None,
    }
    .filter(|k| !k.is_empty() && bookmark_uuid_for(k) == id)
    .unwrap_or(id)
}

fn records(
    b: &Bookmarks,
    roots: &Roots,
    base: &dyn Fn(&str) -> Option<Value>,
) -> IndexMap<String, Value> {
    let mut values = IndexMap::new();
    let mut seen = HashSet::new();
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
            .map(|n| format!("bm:{}", key_of(b, roots, n.id())))
            .collect();
        let places = positions_for(&keys, |k| {
            base(k)
                .as_ref()
                .and_then(Record::of)
                .filter(|r| r.p == parent)
                .map(|r| r.pos)
        });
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
            let rec = Record {
                k: if url.is_some() { "u" } else { "f" }.into(),
                p: parent.to_owned(),
                t: title.clone(),
                u: url,
                a: added_at,
                pos,
            };
            values.insert(key, json!(rec));
        }
        waiting.extend(children.iter().rev().map(|n| n.id().to_owned()));
    }
    values
}

fn merged(b: &Bookmarks, roots: &Roots, visible: &IndexMap<String, Value>) -> Bookmarks {
    let values: IndexMap<String, (String, Record)> = visible
        .iter()
        .filter_map(|(k, v)| {
            let key = k.strip_prefix("bm:").unwrap_or(k);
            Some((bookmark_uuid_for(key), (key.to_owned(), Record::of(v)?)))
        })
        .collect();
    let mut parent_of: HashMap<String, String> = values
        .iter()
        .map(|(id, (_, r))| {
            let parent = match r.p.as_str() {
                "bar" => roots.bar.clone(),
                "other" => roots.other.clone(),
                key => Some(bookmark_uuid_for(key))
                    .filter(|p| values.get(p).is_some_and(|(_, rec)| rec.k == "f"))
                    .unwrap_or_else(|| roots.other.clone()),
            };
            (id.clone(), parent)
        })
        .collect();
    let mut ids: Vec<&String> = values.keys().collect();
    ids.sort();
    for id in ids {
        let (mut seen, mut at) = (HashSet::from([id.clone()]), parent_of[id].clone());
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
            .map(|ids| ids.iter().map(|i| (*i).clone()).collect())
            .unwrap_or_default()
    };

    let gone: HashSet<String> = b
        .subtree(&[roots.bar.clone(), roots.other.clone()])
        .into_iter()
        .filter(|id| *id != roots.bar && *id != roots.other)
        .collect();
    let mut nodes = b.nodes.clone();
    nodes.retain(|id, _| !gone.contains(id));
    for (id, (key, r)) in &values {
        let sync_key = (!is_bookmark_uuid(key)).then(|| key.clone());
        let parent = parent_of[id].clone();
        let node = if r.k == "u" {
            BookmarkNode::Url {
                id: id.clone(),
                parent_id: parent,
                title: r.t.clone(),
                url: r.u.clone().unwrap_or_default(),
                favicon: match b.nodes.get(id) {
                    Some(BookmarkNode::Url { favicon, .. }) => favicon.clone(),
                    _ => None,
                },
                added_at: r.a,
                sync_key,
            }
        } else {
            BookmarkNode::Folder {
                id: id.clone(),
                parent_id: Some(parent),
                title: r.t.clone(),
                children: children_of(id),
                added_at: r.a,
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
        self.read = on_store(&self.host, move |b| {
            b.bookmarks_ready
                .contains(&space)
                .then(|| (b.bookmarks.clone(), b.engine_profile(&space)))
        })?;
        let (b, _) = self.read.as_ref()?;
        Some(extraction(
            b.roots
                .get(&self.space)
                .map(|r| records(b, r, base))
                .unwrap_or_default(),
        ))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _base: &dyn Fn(&str) -> Option<Value>,
    ) -> bool {
        if visible
            .iter()
            .any(|(k, v)| k.starts_with("bm:") && Record::of(v).is_none())
        {
            return false;
        }
        let Some((read, engine)) = self.read.take() else {
            return false;
        };
        let mut tree = read.clone();
        let roots = tree.roots.get(&self.space).cloned().unwrap_or_else(|| {
            tree.engine_roots(&self.space, &engine);
            root_ids_for(&engine)
        });
        let next = merged(&tree, &roots, visible);
        apply_if_unchanged(
            &self.host,
            Some(read),
            |b| b.bookmarks.clone(),
            move |b| {
                b.bookmarks = next;
                true
            },
        )
    }
}
