//! A space's bookmarks (adapters.ts bookmarksAdapter), one record a bookmark or folder. A record's key is its sync key:
//! Chrome's UUID, or for a bookmark synced before Chrome kept them its old id (kept on Chrome's node), so every device
//! names it alike. A key that isn't a UUID becomes the node `bookmark_uuid_for` gives, on every device.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use bay_core::sync::order::assign_positions;
use bay_core::sync::scope::{Adapter, BaseToken, Extraction, PublishPlan};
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
    fn from_node(node: &BookmarkNode, parent: &str, pos: String) -> Self {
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
        Self {
            k: if url.is_some() { "u" } else { "f" }.to_owned(),
            p: parent.to_owned(),
            t: title.clone(),
            u: url,
            a: added_at,
            pos,
        }
    }

    fn of(value: &Value) -> Option<Self> {
        let record = Self::deserialize(value).ok()?;
        record.valid().then_some(record)
    }

    fn parse_str(raw: &str) -> Option<Self> {
        let record: Self = serde_json::from_str(raw).ok()?;
        record.valid().then_some(record)
    }

    fn valid(&self) -> bool {
        matches!(self.k.as_str(), "u" | "f")
            && (self.k != "u" || self.u.is_some())
            && valid_position(&self.pos)
    }
}

/// Persistent cache across sync cycles for one space's bookmarks.
#[derive(Default)]
pub struct BookmarksSyncState {
    last_synced: Option<(u64, BaseToken)>,
}

pub struct BookmarksAdapter {
    host: Arc<dyn Host>,
    space: String,
    /// The tree as last read, and the space's engine profile.
    read: Option<(Bookmarks, String)>,
    /// Fast-path revision and engine profile when `plan_publish` skipped cloning the tree.
    read_rev: Option<(u64, String)>,
    /// Revision waiting to be committed in `on_base_synced`.
    pending_rev: Option<u64>,
    state: Arc<Mutex<BookmarksSyncState>>,
}

impl BookmarksAdapter {
    pub fn new(host: Arc<dyn Host>, space: &str) -> Self {
        Self::with_state(
            host,
            space,
            Arc::new(Mutex::new(BookmarksSyncState::default())),
        )
    }

    pub fn with_state(
        host: Arc<dyn Host>,
        space: &str,
        state: Arc<Mutex<BookmarksSyncState>>,
    ) -> Self {
        Self {
            host,
            space: space.to_owned(),
            read: None,
            read_rev: None,
            pending_rev: None,
            state,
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
    // Depth first: a folder's children, then each child folder's.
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
                    .filter(|record| record.p == parent)
                    .map(|record| record.pos)
            })
            .collect();
        let places = assign_positions(&known);
        for ((node, key), pos) in children.iter().zip(keys).zip(places) {
            let record = Record::from_node(node, parent, pos);
            values.insert(key, json!(record));
        }
        waiting.extend(children.iter().rev().map(|node| node.id().to_owned()));
    }
    values
}

#[derive(Clone, Copy)]
enum ParentSlot {
    Bar,
    Other,
    Folder(usize),
}

/// Pre-parsed, cycle-broken, and sibling-sorted bookmark records built off the UI thread.
struct PreparedBookmarks {
    values: IndexMap<String, (String, Record)>,
    parent_of: Vec<ParentSlot>,
    bar_children: Vec<String>,
    other_children: Vec<String>,
    folder_children: HashMap<usize, Vec<String>>,
}

/// Validates and parses all visible bookmark records once, resolving parents, breaking folder cycles,
/// and sorting sibling lists without touching the live store.
fn prepare_visible(visible: &IndexMap<String, Value>) -> Option<PreparedBookmarks> {
    let mut values: IndexMap<String, (String, Record)> = IndexMap::with_capacity(visible.len());
    for (key, value) in visible {
        if let Some(stripped) = key.strip_prefix("bm:") {
            let record = Record::of(value)?;
            values.insert(bookmark_uuid_for(stripped), (stripped.to_owned(), record));
        } else if let Some(record) = Record::of(value) {
            values.insert(bookmark_uuid_for(key), (key.clone(), record));
        }
    }

    let mut parent_of: Vec<ParentSlot> = Vec::with_capacity(values.len());
    for (_, (_, record)) in &values {
        let slot = match record.p.as_str() {
            "bar" => ParentSlot::Bar,
            "other" => ParentSlot::Other,
            key => {
                let parent_entry = if is_bookmark_uuid(key) {
                    values.get_full(key)
                } else {
                    let parent_uuid = bookmark_uuid_for(key);
                    values.get_full(&parent_uuid)
                };
                match parent_entry {
                    Some((idx, _, (_, p))) if p.k == "f" => ParentSlot::Folder(idx),
                    _ => ParentSlot::Other,
                }
            }
        };
        parent_of.push(slot);
    }

    // Break folder cycles in deterministic sorted node-id order (matching the previous per-id walk)
    // in O(N) without per-node HashSet allocations.
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| {
        values
            .get_index(a)
            .expect("valid index")
            .0
            .cmp(values.get_index(b).expect("valid index").0)
    });
    let mut acyclic = vec![false; values.len()];
    let mut stamp_of = vec![0u32; values.len()];
    let mut stamp = 0u32;
    let mut path = Vec::new();
    for idx in order {
        if acyclic[idx] {
            continue;
        }
        match parent_of[idx] {
            ParentSlot::Bar | ParentSlot::Other => {
                acyclic[idx] = true;
            }
            ParentSlot::Folder(mut at) => {
                if acyclic[at] {
                    acyclic[idx] = true;
                    continue;
                }
                stamp = stamp.wrapping_add(1);
                if stamp == 0 {
                    stamp_of.fill(0);
                    stamp = 1;
                }
                stamp_of[idx] = stamp;
                path.clear();
                path.push(idx);
                let mut cyclic = false;
                loop {
                    if acyclic[at] {
                        break;
                    }
                    if stamp_of[at] == stamp {
                        cyclic = true;
                        break;
                    }
                    stamp_of[at] = stamp;
                    path.push(at);
                    match parent_of[at] {
                        ParentSlot::Folder(next) => at = next,
                        ParentSlot::Bar | ParentSlot::Other => break,
                    }
                }
                if cyclic {
                    parent_of[idx] = ParentSlot::Other;
                    acyclic[idx] = true;
                } else {
                    for &node_idx in &path {
                        acyclic[node_idx] = true;
                    }
                }
            }
        }
    }

    let mut bar_idx: Vec<usize> = Vec::new();
    let mut other_idx: Vec<usize> = Vec::new();
    let mut folder_idx: HashMap<usize, Vec<usize>> = HashMap::new();
    for (idx, slot) in parent_of.iter().enumerate() {
        match *slot {
            ParentSlot::Bar => bar_idx.push(idx),
            ParentSlot::Other => other_idx.push(idx),
            ParentSlot::Folder(p) => folder_idx.entry(p).or_default().push(idx),
        }
    }
    let sort_and_map = |mut indices: Vec<usize>| -> Vec<String> {
        indices.sort_by(|&a, &b| {
            let (_, (a_key, a_rec)) = values.get_index(a).expect("valid index");
            let (_, (b_key, b_rec)) = values.get_index(b).expect("valid index");
            a_rec.pos.cmp(&b_rec.pos).then_with(|| a_key.cmp(b_key))
        });
        indices
            .into_iter()
            .map(|i| values.get_index(i).expect("valid index").0.clone())
            .collect()
    };
    let bar_children = sort_and_map(bar_idx);
    let other_children = sort_and_map(other_idx);
    let folder_children: HashMap<usize, Vec<String>> = folder_idx
        .into_iter()
        .map(|(p, indices)| (p, sort_and_map(indices)))
        .collect();

    Some(PreparedBookmarks {
        values,
        parent_of,
        bar_children,
        other_children,
        folder_children,
    })
}

struct BuiltBookmarks {
    roots: Roots,
    nodes: IndexMap<String, BookmarkNode>,
    bar_children: Vec<String>,
    other_children: Vec<String>,
    values_overlap_roots: bool,
}

impl PreparedBookmarks {
    fn build_nodes(mut self, roots: &Roots) -> BuiltBookmarks {
        let values_overlap_roots =
            self.values.contains_key(&roots.bar) || self.values.contains_key(&roots.other);
        let parent_ids: Vec<String> = self
            .parent_of
            .iter()
            .map(|slot| match *slot {
                ParentSlot::Bar => roots.bar.clone(),
                ParentSlot::Other => roots.other.clone(),
                ParentSlot::Folder(p) => self.values.get_index(p).expect("valid index").0.clone(),
            })
            .collect();
        let mut nodes = IndexMap::with_capacity(self.values.len() + 2);
        if !values_overlap_roots {
            for root_id in [&roots.bar, &roots.other] {
                nodes.insert(
                    root_id.clone(),
                    BookmarkNode::Folder {
                        id: root_id.clone(),
                        parent_id: None,
                        title: String::new(),
                        children: Vec::new(),
                        added_at: JsNumber(0.0),
                        sync_key: None,
                    },
                );
            }
        }
        for ((idx, (id, (key, record))), parent) in
            self.values.into_iter().enumerate().zip(parent_ids)
        {
            let sync_key = (!is_bookmark_uuid(&key)).then_some(key);
            let node = if record.k == "u" {
                BookmarkNode::Url {
                    id: id.clone(),
                    parent_id: parent,
                    title: record.t,
                    url: record.u.unwrap_or_default(),
                    favicon: None,
                    added_at: record.a,
                    sync_key,
                }
            } else {
                BookmarkNode::Folder {
                    id: id.clone(),
                    parent_id: Some(parent),
                    title: record.t,
                    children: self.folder_children.remove(&idx).unwrap_or_default(),
                    added_at: record.a,
                    sync_key,
                }
            };
            nodes.insert(id, node);
        }
        BuiltBookmarks {
            roots: roots.clone(),
            nodes,
            bar_children: self.bar_children,
            other_children: self.other_children,
            values_overlap_roots,
        }
    }
}

fn collect_subtree_refs<'a>(
    nodes: &'a IndexMap<String, BookmarkNode>,
    root_ids: &[&str],
    out: &mut HashSet<&'a str>,
) {
    fn walk<'a>(nodes: &'a IndexMap<String, BookmarkNode>, id: &str, out: &mut HashSet<&'a str>) {
        let Some((key, node)) = nodes.get_key_value(id) else {
            return;
        };
        if !out.insert(key.as_str()) {
            return;
        }
        for child in node.children() {
            walk(nodes, child, out);
        }
    }
    for root in root_ids {
        walk(nodes, root, out);
    }
}

/// Applies pre-built bookmark nodes into `b` in place, returning replaced old nodes (when swapped)
/// so callers can drop them off the UI thread.
fn apply_built_in_place(
    b: &mut Bookmarks,
    roots: &Roots,
    mut built: BuiltBookmarks,
) -> Option<IndexMap<String, BookmarkNode>> {
    let mut gone_refs: HashSet<&str> = HashSet::with_capacity(b.nodes.len());
    collect_subtree_refs(
        &b.nodes,
        &[roots.bar.as_str(), roots.other.as_str()],
        &mut gone_refs,
    );
    gone_refs.remove(roots.bar.as_str());
    gone_refs.remove(roots.other.as_str());

    let has_bar = b.nodes.contains_key(&roots.bar);
    let has_other = b.nodes.contains_key(&roots.other);
    let root_count = if roots.bar != roots.other {
        usize::from(has_bar) + usize::from(has_other)
    } else {
        usize::from(has_bar)
    };
    let only_this_space = b.nodes.len() == gone_refs.len() + root_count;

    if only_this_space && !built.values_overlap_roots && built.roots == *roots {
        drop(gone_refs);
        for (id, old_node) in b.nodes.iter_mut() {
            if let BookmarkNode::Url {
                favicon: old_fav @ Some(_),
                ..
            } = old_node
                && let Some(BookmarkNode::Url { favicon, .. }) = built.nodes.get_mut(id)
            {
                *favicon = old_fav.take();
            }
        }
        for (root_id, root_children) in [
            (&roots.bar, built.bar_children),
            (&roots.other, built.other_children),
        ] {
            if let Some(mut existing) = b.nodes.swap_remove(root_id) {
                if let BookmarkNode::Folder { children, .. } = &mut existing {
                    *children = root_children;
                }
                built.nodes.insert(root_id.clone(), existing);
            } else {
                built.nodes.swap_remove(root_id);
            }
        }
        return Some(std::mem::replace(&mut b.nodes, built.nodes));
    }

    let keep_mask: Vec<bool> = b
        .nodes
        .keys()
        .map(|id| !gone_refs.contains(id.as_str()))
        .collect();
    drop(gone_refs);

    if !built.values_overlap_roots {
        built.nodes.swap_remove(&built.roots.bar);
        built.nodes.swap_remove(&built.roots.other);
    }
    if built.roots != *roots {
        for node in built.nodes.values_mut() {
            match node {
                BookmarkNode::Url { parent_id, .. } => {
                    if *parent_id == built.roots.bar {
                        parent_id.clone_from(&roots.bar);
                    } else if *parent_id == built.roots.other {
                        parent_id.clone_from(&roots.other);
                    }
                }
                BookmarkNode::Folder {
                    parent_id: Some(parent_id),
                    ..
                } => {
                    if *parent_id == built.roots.bar {
                        parent_id.clone_from(&roots.bar);
                    } else if *parent_id == built.roots.other {
                        parent_id.clone_from(&roots.other);
                    }
                }
                BookmarkNode::Folder {
                    parent_id: None, ..
                } => {}
            }
        }
    }

    for (id, old_node) in b.nodes.iter_mut() {
        if let BookmarkNode::Url {
            favicon: old_fav @ Some(_),
            ..
        } = old_node
            && let Some(BookmarkNode::Url { favicon, .. }) = built.nodes.get_mut(id)
        {
            *favicon = old_fav.take();
        }
    }

    let mut idx = 0usize;
    b.nodes.retain(|_, _| {
        let keep = keep_mask[idx];
        idx += 1;
        keep
    });
    for (id, node) in built.nodes {
        b.nodes.insert(id, node);
    }
    for (root_id, root_children) in [
        (&roots.bar, built.bar_children),
        (&roots.other, built.other_children),
    ] {
        if let Some(BookmarkNode::Folder { children, .. }) = b.nodes.get_mut(root_id) {
            *children = root_children;
        }
    }
    None
}

/// Incremental delta of the tree's records against raw canonical `base` JSON.
fn diff_records(
    b: &Bookmarks,
    roots: &Roots,
    base: &IndexMap<String, String>,
) -> (IndexMap<String, Value>, Vec<String>) {
    let mut upserts = IndexMap::new();
    let mut seen_folders = HashSet::new();
    let mut seen_base = vec![false; base.len()];
    let mut waiting = vec![roots.other.clone(), roots.bar.clone()];
    while let Some(folder) = waiting.pop() {
        if !b.nodes.get(&folder).is_some_and(BookmarkNode::is_folder)
            || !seen_folders.insert(folder.clone())
        {
            continue;
        }
        let parent = key_of(b, roots, &folder);
        let children = b.folder_children(&folder);
        let mut keys: Vec<String> = Vec::with_capacity(children.len());
        let mut base_entries: Vec<Option<(usize, Option<Record>)>> =
            Vec::with_capacity(children.len());
        let mut known_pos: Vec<Option<String>> = Vec::with_capacity(children.len());
        for node in &children {
            let key = format!("bm:{}", key_of(b, roots, node.id()));
            if let Some((idx, _, raw)) = base.get_full(&key) {
                let parsed = Record::parse_str(raw);
                let pos = parsed
                    .as_ref()
                    .filter(|record| record.p == parent)
                    .map(|record| record.pos.clone());
                known_pos.push(pos);
                base_entries.push(Some((idx, parsed)));
            } else {
                known_pos.push(None);
                base_entries.push(None);
            }
            keys.push(key);
        }
        let places = assign_positions(&known_pos);
        for (((node, key), pos), base_entry) in
            children.iter().zip(keys).zip(places).zip(base_entries)
        {
            let record = Record::from_node(node, parent, pos);
            let mut unchanged = false;
            if let Some((idx, parsed)) = base_entry {
                seen_base[idx] = true;
                if let Some(existing) = parsed {
                    unchanged = existing == record;
                }
            }
            if !unchanged {
                upserts.insert(key, json!(record));
            }
        }
        waiting.extend(children.iter().rev().map(|node| node.id().to_owned()));
    }
    let mut removals = Vec::new();
    for (idx, (key, _)) in base.iter().enumerate() {
        if !seen_base[idx] && key.starts_with("bm:") {
            removals.push(key.clone());
        }
    }
    (upserts, removals)
}

impl Adapter for BookmarksAdapter {
    fn prefix(&self) -> &str {
        "bm:"
    }

    fn plan_publish(&mut self, base: &IndexMap<String, String>, token: BaseToken) -> PublishPlan {
        let space = self.space.clone();
        let cached = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_synced;
        enum ReadResult {
            NotReady,
            Unchanged(u64, String),
            Loaded(u64, Box<Bookmarks>, String),
        }
        let Some(result) = on_store(&self.host, move |b| {
            if !b.bookmarks_ready.contains(&space) {
                return ReadResult::NotReady;
            }
            let rev = b.bookmarks.rev();
            let engine = b.engine_profile(&space);
            if cached == Some((rev, token)) {
                ReadResult::Unchanged(rev, engine)
            } else {
                ReadResult::Loaded(rev, Box::new(b.bookmarks.clone()), engine)
            }
        }) else {
            return PublishPlan::Skip;
        };
        match result {
            ReadResult::NotReady => {
                self.read = None;
                self.read_rev = None;
                PublishPlan::Skip
            }
            ReadResult::Unchanged(rev, engine) => {
                self.read = None;
                self.read_rev = Some((rev, engine));
                PublishPlan::Skip
            }
            ReadResult::Loaded(rev, tree, engine) => {
                let (upserts, removals) = match tree.roots.get(&self.space) {
                    Some(roots) => diff_records(&tree, roots, base),
                    None => (
                        IndexMap::new(),
                        base.keys()
                            .filter(|key| key.starts_with("bm:"))
                            .cloned()
                            .collect(),
                    ),
                };
                self.read = Some((*tree, engine));
                self.read_rev = None;
                if upserts.is_empty() && removals.is_empty() {
                    self.state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .last_synced = Some((rev, token));
                    PublishPlan::Skip
                } else {
                    self.pending_rev = Some(rev);
                    PublishPlan::Delta { upserts, removals }
                }
            }
        }
    }

    fn on_base_synced(&mut self, token: BaseToken) {
        if let Some(rev) = self.pending_rev.take() {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last_synced = Some((rev, token));
        }
    }

    fn extract(&mut self, base: &dyn Fn(&str) -> Option<Value>) -> Option<Extraction> {
        let space = self.space.clone();
        // Before the tree is read from Chrome it's empty, which would read as every bookmark deleted.
        self.read = on_store(&self.host, move |b| {
            b.bookmarks_ready
                .contains(&space)
                .then(|| (b.bookmarks.clone(), b.engine_profile(&space)))
        })?;
        self.read_rev = None;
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
        let Some(prepared) = prepare_visible(visible) else {
            return false;
        };
        if let Some((mut tree, engine)) = self.read.take() {
            let expected_rev = tree.rev();
            let roots = match tree.roots.get(&self.space) {
                Some(roots) => roots.clone(),
                None => {
                    tree.engine_roots(&self.space, &engine);
                    root_ids_for(&engine)
                }
            };
            let built = prepared.build_nodes(&roots);
            let _dropped = apply_built_in_place(&mut tree, &roots, built);
            let old = on_store(&self.host, move |b| {
                if b.bookmarks.rev() != expected_rev {
                    return None;
                }
                let old_nodes = std::mem::replace(&mut b.bookmarks.nodes, tree.nodes);
                b.bookmarks.roots = tree.roots;
                b.bookmarks.mark_changed();
                Some(old_nodes)
            });
            return old.flatten().is_some();
        }
        let Some((expected_rev, engine)) = self.read_rev.take() else {
            return false;
        };
        let expected_roots = root_ids_for(&engine);
        let built = prepared.build_nodes(&expected_roots);
        let space = self.space.clone();
        let old = on_store(&self.host, move |b| {
            if b.bookmarks.rev() != expected_rev {
                return None;
            }
            let roots = match b.bookmarks.roots.get(&space) {
                Some(roots) => roots.clone(),
                None => b.bookmarks.engine_roots(&space, &engine),
            };
            let swapped = apply_built_in_place(&mut b.bookmarks, &roots, built);
            b.bookmarks.mark_changed();
            Some(swapped)
        });
        old.flatten().is_some()
    }
}
