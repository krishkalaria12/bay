//! Chrome's bookmarks and the store's tree of them, kept alike (lib/bookmarkService.ts). Each engine profile's tree is
//! read from Chrome at launch and again when something else changes it (an extension, Chrome's UI); each change to the
//! store's tree goes to Chrome as the ops that make Chrome's tree the same (`shadow` is what Chrome has; the app's own
//! ops raise no event there). Until Chrome's tree arrives, the tree Chrome confirmed last (the cache) shows.
//!
//! No engine here: `BookmarkSync` says what to ask of Chrome (`Job`), and the app hands back the answers.

use std::collections::{HashMap, HashSet, VecDeque};

use bay_state::store::{BookmarkNode, Bookmarks, Roots, is_incognito_space, root_ids_for};
use bay_state::{Browser, DataDir, JsNumber};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bookmark_move::{LEGACY_FILE, launch_trees, moves, read_legacy};
use crate::saver::{Writer, retry_after};

pub const CACHE_FILE: &str = "bookmarks-cache.json";

#[derive(Clone, Debug, PartialEq)]
pub struct FlatNode {
    pub folder: bool,
    pub parent: Option<String>,
    pub title: String,
    pub url: Option<String>,
    pub added_at: f64,
    pub key: Option<String>,
}

/// A tree as the diff reads it: each node's place and fields (in the order walked), and each folder's children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flat {
    pub nodes: IndexMap<String, FlatNode>,
    pub children: HashMap<String, Vec<String>>,
}

/// A change to Chrome's tree (nn_bookmarks_apply). `index` is the node's index among `parent`'s children once added
/// or moved; `parent` is "bar", "other" or a folder's id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum BookmarkOp {
    #[serde(rename_all = "camelCase")]
    Add {
        id: String,
        k: String,
        t: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        u: Option<String>,
        a: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        parent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        if_absent: bool,
    },
    Move {
        id: String,
        parent: String,
        index: usize,
    },
    Update {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        t: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        u: Option<String>,
    },
    Remove {
        id: String,
    },
}

/// The store's tree under an engine profile's roots. A node reachable twice (a broken tree) counts once.
pub fn flat_from_store(b: &Bookmarks, engine: &str) -> Flat {
    let roots = root_ids_for(engine);
    let mut flat = Flat::default();
    fn walk(b: &Bookmarks, flat: &mut Flat, id: &str, parent: Option<&str>) {
        let Some(node) = b.nodes.get(id) else {
            return;
        };
        if flat.nodes.contains_key(id) {
            return;
        }
        let (folder, title, url, added_at, key) = match node {
            BookmarkNode::Url {
                title,
                url,
                added_at,
                sync_key,
                ..
            } => (false, title, Some(url.clone()), added_at.0, sync_key),
            BookmarkNode::Folder {
                title,
                added_at,
                sync_key,
                ..
            } => (true, title, None, added_at.0, sync_key),
        };
        flat.nodes.insert(
            id.to_owned(),
            FlatNode {
                folder,
                parent: parent.map(str::to_owned),
                title: title.clone(),
                url,
                added_at,
                key: key.clone(),
            },
        );
        if !folder {
            return;
        }
        let mut kids = Vec::new();
        for c in node.children() {
            if !b.nodes.contains_key(c) || flat.nodes.contains_key(c) {
                continue;
            }
            walk(b, flat, c, Some(id));
            kids.push(c.clone());
        }
        flat.children.insert(id.to_owned(), kids);
    }
    walk(b, &mut flat, &roots.bar, None);
    walk(b, &mut flat, &roots.other, None);
    flat
}

/// Chrome's tree as nn_bookmarks_tree answers it (`{bar, other}`, each `{id, k, t, u?, a, key?, c?}`).
pub fn flat_from_engine(tree: &Value, engine: &str) -> Option<Flat> {
    let roots = root_ids_for(engine);
    let mut flat = Flat::default();
    fn walk(flat: &mut Flat, node: &Value, id: &str, parent: Option<&str>) {
        let folder = node.get("k").and_then(Value::as_str) != Some("u");
        let text = |key: &str| node.get(key).and_then(Value::as_str).map(str::to_owned);
        flat.nodes.insert(
            id.to_owned(),
            FlatNode {
                folder,
                parent: parent.map(str::to_owned),
                title: text("t").unwrap_or_default(),
                url: (!folder).then(|| text("u").unwrap_or_default()),
                added_at: node.get("a").and_then(Value::as_f64).unwrap_or(0.),
                key: text("key"),
            },
        );
        if !folder {
            return;
        }
        let kids = node
            .get("c")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let ids: Vec<String> = kids
            .iter()
            .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        flat.children.insert(id.to_owned(), ids);
        for c in kids {
            if let Some(cid) = c.get("id").and_then(Value::as_str) {
                walk(flat, c, cid, Some(id));
            }
        }
    }
    walk(&mut flat, tree.get("bar")?, &roots.bar, None);
    walk(&mut flat, tree.get("other")?, &roots.other, None);
    Some(flat)
}

fn op_parent(roots: &Roots, id: &str) -> String {
    if id == roots.bar {
        "bar".to_owned()
    } else if id == roots.other {
        "other".to_owned()
    } else {
        id.to_owned()
    }
}

fn flat_parent(roots: &Roots, id: &str) -> String {
    match id {
        "bar" => roots.bar.clone(),
        "other" => roots.other.clone(),
        _ => id.to_owned(),
    }
}

/// The ops that turn `from` into `to` (bookmarkOps): adds and moves top-down, so each folder is in place before what
/// goes into it, then removals of what's left, topmost first. A move's index is the node's index once moved.
pub fn bookmark_ops(from: &Flat, to: &Flat, engine: &str) -> Vec<BookmarkOp> {
    let roots = root_ids_for(engine);
    let mut parent_of: HashMap<&str, Option<&str>> =
        HashMap::with_capacity(from.nodes.len().max(to.nodes.len()));
    for (id, n) in &from.nodes {
        parent_of.insert(id.as_str(), n.parent.as_deref());
    }
    // Each folder's remaining (unplaced) children from `from`, with `None` tombstones for nodes
    // moved away, plus O(1) lookup from node id -> slot index in its current parent's vec.
    let mut folder_kids: HashMap<&str, Vec<Option<&str>>> =
        HashMap::with_capacity(from.children.len());
    let mut slot_of: HashMap<&str, usize> = HashMap::with_capacity(from.nodes.len());
    for (folder, children) in &from.children {
        let mut slots = Vec::with_capacity(children.len());
        for (idx, child) in children.iter().enumerate() {
            let child_str = child.as_str();
            slots.push(Some(child_str));
            if from.nodes.get(child_str).and_then(|n| n.parent.as_deref()) == Some(folder.as_str())
            {
                slot_of.entry(child_str).or_insert(idx);
            }
        }
        folder_kids.insert(folder.as_str(), slots);
    }

    let mut ops = Vec::new();
    let mut queue: VecDeque<&str> = [roots.bar.as_str(), roots.other.as_str()].into();
    while let Some(folder) = queue.pop_front() {
        let mut items = folder_kids.remove(folder).unwrap_or_default();
        let mut cursor = 0usize;
        let mut placed = 0usize;
        let wanted = to.children.get(folder).map(Vec::as_slice).unwrap_or(&[]);
        for (index, id) in wanted.iter().enumerate() {
            let id_str = id.as_str();
            let Some(node) = to.nodes.get(id_str) else {
                continue;
            };
            let was = from.nodes.get(id_str);
            if !parent_of.contains_key(id_str) {
                ops.push(BookmarkOp::Add {
                    id: id.clone(),
                    k: if node.folder { "f" } else { "u" }.to_owned(),
                    t: node.title.clone(),
                    u: node.url.clone(),
                    a: node.added_at,
                    key: node.key.clone(),
                    parent: op_parent(&roots, folder),
                    index: Some(index),
                    if_absent: false,
                });
                parent_of.insert(id_str, Some(folder));
                if node.folder {
                    folder_kids.insert(id_str, Vec::new());
                }
                placed += 1;
            } else {
                while cursor < items.len() && items[cursor].is_none() {
                    cursor += 1;
                }
                let old_parent = parent_of.get(id_str).copied().flatten();
                let at_index = if old_parent != Some(folder) {
                    false
                } else if placed == index {
                    items.get(cursor).copied().flatten() == Some(id_str)
                } else {
                    let skip = index - placed;
                    items[cursor..].iter().filter_map(|slot| *slot).nth(skip) == Some(id_str)
                };
                if at_index {
                    if let Some(slot) = slot_of.remove(id_str)
                        && slot < items.len()
                    {
                        items[slot] = None;
                    }
                    if placed == index {
                        cursor += 1;
                        placed += 1;
                    }
                } else {
                    if let Some(slot) = slot_of.remove(id_str) {
                        if old_parent == Some(folder) {
                            if slot < items.len() {
                                items[slot] = None;
                            }
                        } else if let Some(old_p) = old_parent
                            && let Some(old_items) = folder_kids.get_mut(old_p)
                            && slot < old_items.len()
                        {
                            old_items[slot] = None;
                        }
                    }
                    parent_of.insert(id_str, Some(folder));
                    ops.push(BookmarkOp::Move {
                        id: id.clone(),
                        parent: op_parent(&roots, folder),
                        index,
                    });
                    placed += 1;
                }
                if let Some(was) = was
                    && (was.title != node.title || (node.url.is_some() && was.url != node.url))
                {
                    ops.push(BookmarkOp::Update {
                        id: id.clone(),
                        t: Some(node.title.clone()),
                        u: node.url.clone(),
                    });
                }
            }
            if node.folder {
                queue.push_back(id_str);
            }
        }
    }
    for (id, n) in &from.nodes {
        if to.nodes.contains_key(id) || n.parent.is_none() {
            continue;
        }
        let mut under = false;
        let mut at = parent_of.get(id.as_str()).copied().flatten();
        while let Some(p) = at {
            if !to.nodes.contains_key(p) {
                under = true;
                break;
            }
            at = parent_of.get(p).copied().flatten();
        }
        if !under {
            ops.push(BookmarkOp::Remove { id: id.clone() });
        }
    }
    ops
}

/// What Chrome keeps as a bookmark's URL (roughly GURL's validity: a scheme and something after it).
fn keeps_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    !rest.is_empty()
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// `ops` applied to a tree as Chrome applies them (applyOps): in order, stopping at the first that can't apply. For
/// merging the app's edits into a tree read from Chrome meanwhile.
pub fn apply_ops(tree: &Flat, ops: &[BookmarkOp], engine: &str) -> Flat {
    apply_ops_counted(tree, ops, engine).0
}

fn detach_from_parent(flat: &mut Flat, id: &str) {
    let parent = flat.nodes.get(id).and_then(|n| n.parent.clone());
    if let Some(list) = parent.and_then(|p| flat.children.get_mut(&p))
        && let Some(i) = list.iter().position(|x| x == id)
    {
        list.remove(i);
    }
}

fn attach_to_parent(flat: &mut Flat, id: &str, parent: &str, index: Option<usize>) {
    let list = flat.children.entry(parent.to_owned()).or_default();
    let at = index.unwrap_or(list.len()).min(list.len());
    list.insert(at, id.to_owned());
    if let Some(n) = flat.nodes.get_mut(id) {
        n.parent = Some(parent.to_owned());
    }
}

fn is_ancestor_of(flat: &Flat, id: &str, of: &str) -> bool {
    let mut at = Some(of);
    while let Some(a) = at {
        if a == id {
            return true;
        }
        at = flat.nodes.get(a).and_then(|n| n.parent.as_deref());
    }
    false
}

/// Applies one op in place; returns `false` without mutating `flat` when the op cannot apply.
fn apply_one_op(flat: &mut Flat, op: &BookmarkOp, roots: &Roots) -> bool {
    match op {
        BookmarkOp::Remove { id } => {
            if flat.nodes.get(id).is_none_or(|n| n.parent.is_none()) {
                return false;
            }
            detach_from_parent(flat, id);
            let mut removed = Vec::new();
            let mut stack = vec![id.clone()];
            while let Some(d) = stack.pop() {
                if let Some(kids) = flat.children.remove(&d) {
                    stack.extend(kids);
                }
                removed.push(d);
            }
            if removed.len() == 1 {
                flat.nodes.swap_remove(&removed[0]);
            } else {
                let drop_set: HashSet<String> = removed.into_iter().collect();
                flat.nodes.retain(|k, _| !drop_set.contains(k));
            }
        }
        BookmarkOp::Update { id, t, u } => {
            let Some(node) = flat.nodes.get_mut(id).filter(|n| n.parent.is_some()) else {
                return false;
            };
            if let Some(t) = t {
                node.title.clone_from(t);
            }
            if let Some(u) = u.as_ref().filter(|u| !node.folder && keeps_url(u)) {
                node.url = Some(u.clone());
            }
        }
        BookmarkOp::Move { id, parent, index } => {
            let parent = flat_parent(roots, parent);
            if !flat.nodes.get(&parent).is_some_and(|n| n.folder)
                || flat.nodes.get(id).is_none_or(|n| n.parent.is_none())
                || is_ancestor_of(flat, id, &parent)
            {
                return false;
            }
            detach_from_parent(flat, id);
            attach_to_parent(flat, id, &parent, Some(*index));
        }
        BookmarkOp::Add {
            id,
            k,
            t,
            u,
            a,
            key,
            parent,
            index,
            if_absent,
        } => {
            let parent = flat_parent(roots, parent);
            if !flat.nodes.get(&parent).is_some_and(|n| n.folder) {
                return false;
            }
            let exists = flat.nodes.contains_key(id);
            if exists && *if_absent {
                return true;
            }
            if exists {
                if flat.nodes.get(id).is_none_or(|n| n.parent.is_none())
                    || is_ancestor_of(flat, id, &parent)
                {
                    return false;
                }
                detach_from_parent(flat, id);
                attach_to_parent(flat, id, &parent, *index);
                if let Some(node) = flat.nodes.get_mut(id) {
                    node.title.clone_from(t);
                    if let Some(u) = u.as_ref().filter(|u| !node.folder && keeps_url(u)) {
                        node.url = Some(u.clone());
                    }
                }
                return true;
            }
            // Chrome drops an add whose URL it can't keep, and goes on.
            let folder = k == "f";
            if !folder && !keeps_url(u.as_deref().unwrap_or_default()) {
                return true;
            }
            flat.nodes.insert(
                id.clone(),
                FlatNode {
                    folder,
                    parent: Some(parent.clone()),
                    title: t.clone(),
                    url: (!folder).then(|| u.clone().unwrap_or_default()),
                    added_at: *a,
                    key: key.clone(),
                },
            );
            if folder {
                flat.children.insert(id.clone(), Vec::new());
            }
            attach_to_parent(flat, id, &parent, *index);
        }
    }
    true
}

/// `apply_ops`, and whether every op applied (Chrome's `skipped` is 0).
pub fn apply_ops_counted(tree: &Flat, ops: &[BookmarkOp], engine: &str) -> (Flat, bool) {
    let roots = root_ids_for(engine);
    let mut flat = tree.clone();
    for op in ops {
        if !apply_one_op(&mut flat, op, &roots) {
            return (flat, false);
        }
    }
    (flat, true)
}

/// Replays independent local edits after a concurrent Chrome change. A missing
/// update/move loses to the external change, but cannot discard later additions.
fn rebase_ops(tree: &Flat, desired: &Flat, ops: &[BookmarkOp], engine: &str) -> Flat {
    let (merged, complete) = apply_ops_counted(tree, ops, engine);
    if complete
        && tree
            .nodes
            .keys()
            .filter(|id| desired.nodes.contains_key(*id))
            .all(|id| merged.nodes.contains_key(id))
    {
        return merged;
    }
    let roots = root_ids_for(engine);
    fn restore_folder(flat: &mut Flat, desired: &Flat, id: &str, roots: &Roots) -> bool {
        if let Some(node) = flat.nodes.get(id) {
            return node.folder;
        }
        let Some(node) = desired.nodes.get(id).filter(|node| node.folder) else {
            return false;
        };
        let Some(parent) = node.parent.as_deref() else {
            return false;
        };
        if !restore_folder(flat, desired, parent, roots) {
            return false;
        }
        let op = BookmarkOp::Add {
            id: id.to_owned(),
            k: "f".into(),
            t: node.title.clone(),
            u: None,
            a: node.added_at,
            key: node.key.clone(),
            parent: op_parent(roots, parent),
            index: None,
            if_absent: true,
        };
        apply_one_op(flat, &op, roots)
    }
    let mut flat = tree.clone();
    for op in ops {
        if let BookmarkOp::Remove { id } = op {
            let mut descendants = vec![id.as_str()];
            let mut keeps_local_node = false;
            while let Some(id) = descendants.pop() {
                if desired.nodes.contains_key(id) {
                    keeps_local_node = true;
                    break;
                }
                if let Some(children) = flat.children.get(id) {
                    descendants.extend(children.iter().map(String::as_str));
                }
            }
            // A conflicting move may have left retained bookmarks in this subtree.
            if keeps_local_node {
                continue;
            }
        }
        if let BookmarkOp::Add { parent, .. } = op {
            let parent = flat_parent(&roots, parent);
            if !restore_folder(&mut flat, desired, &parent, &roots) {
                continue;
            }
        }
        let _ = apply_one_op(&mut flat, op, &roots);
    }
    flat
}

fn spaces_using(b: &Browser, engine: &str) -> Vec<String> {
    b.spaces
        .keys()
        .filter(|id| !is_incognito_space(id) && b.engine_profile(id) == engine)
        .cloned()
        .collect()
}

fn adopted_title<'a>(roots: &Roots, id: &str, title: &'a str) -> &'a str {
    if id == roots.bar {
        "Bookmarks Bar"
    } else if id == roots.other {
        "Other Bookmarks"
    } else {
        title
    }
}

/// Whether `a` and `b` produce the exact same store subtree under `roots` when adopted.
fn same_adopted_tree(a: &Flat, b: &Flat, roots: &Roots) -> bool {
    if a.nodes.len() != b.nodes.len() || a.children.len() != b.children.len() {
        return false;
    }
    for (id, na) in &a.nodes {
        let Some(nb) = b.nodes.get(id) else {
            return false;
        };
        if na.folder != nb.folder
            || na.parent != nb.parent
            || adopted_title(roots, id, &na.title) != adopted_title(roots, id, &nb.title)
            || na.url != nb.url
            || na.added_at != nb.added_at
            || na.key != nb.key
        {
            return false;
        }
        if na.folder && a.children.get(id) != b.children.get(id) {
            return false;
        }
    }
    true
}

/// Whether `b`'s reachable subtree under `roots` already matches `flat` as `adopt` would write it.
fn store_matches_flat(b: &Bookmarks, flat: &Flat, roots: &Roots) -> bool {
    if !flat.nodes.contains_key(&roots.bar) || !flat.nodes.contains_key(&roots.other) {
        return false;
    }
    let mut visited = 0usize;
    let mut stack: Vec<(&str, Option<&str>)> =
        vec![(roots.other.as_str(), None), (roots.bar.as_str(), None)];
    while let Some((id, parent)) = stack.pop() {
        let (Some(store_node), Some(flat_node)) = (b.nodes.get(id), flat.nodes.get(id)) else {
            return false;
        };
        if flat_node.parent.as_deref() != parent {
            return false;
        }
        let expected_title = adopted_title(roots, id, &flat_node.title);
        match store_node {
            BookmarkNode::Folder {
                parent_id,
                title,
                children,
                added_at,
                sync_key,
                ..
            } => {
                if !flat_node.folder
                    || parent_id.as_deref() != parent
                    || title != expected_title
                    || added_at.0 != flat_node.added_at
                    || sync_key != &flat_node.key
                {
                    return false;
                }
                let expected_kids = flat.children.get(id).map(Vec::as_slice).unwrap_or(&[]);
                if children.as_slice() != expected_kids {
                    return false;
                }
                visited += 1;
                if visited > flat.nodes.len() {
                    return false;
                }
                for c in children.iter().rev() {
                    stack.push((c.as_str(), Some(id)));
                }
            }
            BookmarkNode::Url {
                parent_id,
                title,
                url,
                added_at,
                sync_key,
                ..
            } => {
                if flat_node.folder
                    || parent_id != parent.unwrap_or("")
                    || title != expected_title
                    || url != flat_node.url.as_deref().unwrap_or("")
                    || added_at.0 != flat_node.added_at
                    || sync_key != &flat_node.key
                {
                    return false;
                }
                visited += 1;
                if visited > flat.nodes.len() {
                    return false;
                }
            }
        }
    }
    visited == flat.nodes.len()
}

fn collect_subtree_ids(b: &Bookmarks, roots: &Roots) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut stack = vec![roots.bar.as_str(), roots.other.as_str()];
    while let Some(id) = stack.pop() {
        let Some(node) = b.nodes.get(id) else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        for c in node.children() {
            if b.nodes.contains_key(c) && !seen.contains(c) {
                stack.push(c.as_str());
            }
        }
    }
    seen
}

fn mark_roots_ready(b: &mut Browser, engine: &str, roots: &Roots, ready: bool) -> bool {
    let mut roots_changed = false;
    for space in spaces_using(b, engine) {
        if b.bookmarks.roots.get(&space) != Some(roots) {
            b.bookmarks.roots.insert(space.clone(), roots.clone());
            roots_changed = true;
        }
        if ready {
            b.bookmarks_ready.insert(space);
        }
    }
    roots_changed
}

/// Puts a tree in the store (adopt): the engine's subtree is replaced; icons the store knew stay. `ready`: the spaces
/// using it count as read from Chrome.
pub fn adopt(b: &mut Browser, engine: &str, flat: &Flat, ready: bool) {
    let roots = root_ids_for(engine);
    let old_ids = collect_subtree_ids(&b.bookmarks, &roots);
    let mut favicons: HashMap<String, String> = HashMap::new();
    if !old_ids.is_empty() {
        let prev = std::mem::take(&mut b.bookmarks.nodes);
        let mut next =
            IndexMap::with_capacity(prev.len().saturating_sub(old_ids.len()) + flat.nodes.len());
        for (id, node) in prev {
            if old_ids.contains(&id) {
                if let BookmarkNode::Url {
                    favicon: Some(icon),
                    ..
                } = node
                {
                    favicons.insert(id, icon);
                }
            } else {
                next.insert(id, node);
            }
        }
        b.bookmarks.nodes = next;
    } else {
        b.bookmarks.nodes.reserve(flat.nodes.len());
    }
    for (id, n) in &flat.nodes {
        let node = if n.folder {
            BookmarkNode::Folder {
                id: id.clone(),
                parent_id: n.parent.clone(),
                title: adopted_title(&roots, id, &n.title).to_owned(),
                children: flat.children.get(id).cloned().unwrap_or_default(),
                added_at: JsNumber(n.added_at),
                sync_key: n.key.clone(),
            }
        } else {
            BookmarkNode::Url {
                id: id.clone(),
                parent_id: n.parent.clone().unwrap_or_default(),
                title: n.title.clone(),
                url: n.url.clone().unwrap_or_default(),
                favicon: favicons.remove(id),
                added_at: JsNumber(n.added_at),
                sync_key: n.key.clone(),
            }
        };
        b.bookmarks.nodes.insert(id.clone(), node);
    }
    mark_roots_ready(b, engine, &roots, ready);
    b.bookmarks.mark_changed();
}

#[derive(Serialize, Deserialize)]
struct CacheDoc {
    version: u32,
    trees: IndexMap<String, Vec<BookmarkNode>>,
}

/// The cache's trees, by engine profile (bookmarks-cache.json).
pub fn read_cache(json: Option<&str>) -> IndexMap<String, Flat> {
    let Some(doc) = json
        .and_then(|j| serde_json::from_str::<CacheDoc>(j).ok())
        .filter(|d| d.version == 1)
    else {
        return IndexMap::new();
    };
    doc.trees
        .into_iter()
        .filter_map(|(engine, nodes)| {
            let roots = root_ids_for(&engine);
            let b = Bookmarks::from_parts(
                nodes.into_iter().map(|n| (n.id().to_owned(), n)).collect(),
                IndexMap::new(),
            );
            (b.nodes.contains_key(&roots.bar) && b.nodes.contains_key(&roots.other))
                .then(|| (engine.clone(), flat_from_store(&b, &engine)))
        })
        .collect()
}

/// What to ask of Chrome for a profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Watch the profile's changes and read its tree (nn_bookmarks_watch, nn_bookmarks_tree).
    Read { profile: String },
    /// Send these ops (nn_bookmarks_apply).
    Apply {
        profile: String,
        ops: Vec<BookmarkOp>,
    },
    /// Add the old bookmarks.json's bookmarks (nn_bookmarks_apply); `move_done` takes the answer.
    Move {
        profile: String,
        ops: Vec<BookmarkOp>,
    },
}

/// The old bookmarks.json on its way into Chrome: nothing is read until it's there.
#[derive(Default)]
enum Move {
    #[default]
    None,
    /// What's still to send, and whether a profile's is in flight.
    Moving {
        left: VecDeque<(String, Vec<BookmarkOp>)>,
        busy: bool,
    },
    /// In Chrome: the file can go.
    Moved,
    /// Chrome didn't take it, or it couldn't be read: the file stays for the next launch.
    Kept,
}

#[derive(Default)]
struct EngineState {
    /// Chrome's tree as last read or confirmed; None until the first read.
    shadow: Option<Flat>,
    /// What the store showed before the first read (the cache or migrated legacy file): the base
    /// the launch's edits are made against.
    shown: Option<Flat>,
    /// True when `shown` was loaded from `bookmarks-cache.json` (not legacy `bookmarks.json`).
    from_cache: bool,
    busy: bool,
    need_read: bool,
    need_push: bool,
    /// The tree an apply in flight makes Chrome's, once it's confirmed.
    pending: Option<Flat>,
}

/// Each engine profile's work, one step at a time (a read, or a batch of ops), so each batch is computed against what
/// Chrome confirmed, never against a batch still in flight.
#[derive(Default)]
pub struct BookmarkSync {
    engines: HashMap<String, EngineState>,
    /// The store's bookmarks revision as last seen, to notice its edits in O(1).
    seen_rev: Option<u64>,
    started: bool,
    cache_due: bool,
    cache_writer: Option<Writer>,
    moving: Move,
}

impl BookmarkSync {
    /// Shows the cache's trees until Chrome's arrive, and asks for each profile's.
    pub fn start(&mut self, b: &mut Browser, cache: Option<&str>) {
        if self.started {
            return;
        }
        self.started = true;
        let profiles = b.engine_profiles();
        for (engine, flat) in read_cache(cache) {
            if !profiles.contains(&engine) {
                continue;
            }
            adopt(b, &engine, &flat, false);
            let state = self.engines.entry(engine).or_default();
            state.shown = Some(flat);
            state.from_cache = true;
        }
        for profile in profiles {
            self.engines.entry(profile).or_default().need_read = true;
        }
        self.seen_rev = Some(b.bookmarks.rev());
    }

    /// Moves the app's old bookmarks.json into Chrome before any tree is read (migrate): its trees show meanwhile at a
    /// launch with no cache. Call right after `start`.
    pub fn move_in(&mut self, b: &mut Browser, json: &str) {
        let legacy = match read_legacy(json) {
            Ok(Some(legacy)) => legacy,
            Ok(None) => return,
            Err(error) => {
                eprintln!("bay: the old {LEGACY_FILE} couldn't be read: {error}");
                self.moving = Move::Kept;
                return;
            }
        };
        if self.engines.values().all(|e| e.shown.is_none()) {
            for (engine, flat) in launch_trees(b, &legacy) {
                adopt(b, &engine, &flat, false);
                self.engines.entry(engine).or_default().shown = Some(flat);
            }
            self.seen_rev = Some(b.bookmarks.rev());
        }
        let left: VecDeque<_> = moves(b, &legacy).into();
        self.moving = if left.is_empty() {
            Move::Moved
        } else {
            Move::Moving { left, busy: false }
        };
    }

    /// Chrome answered a `Job::Move`: true when it skipped none (an add whose address it can't keep is dropped).
    pub fn move_done(&mut self, ok: bool) {
        match &mut self.moving {
            Move::Moving { .. } if !ok => self.moving = Move::Kept,
            Move::Moving { left, .. } if left.is_empty() => self.moving = Move::Moved,
            Move::Moving { busy, .. } => *busy = false,
            _ => {}
        }
    }

    /// Whether the old file is in Chrome now and can go; true once.
    pub fn take_moved(&mut self) -> bool {
        let moved = matches!(self.moving, Move::Moved);
        if moved {
            self.moving = Move::None;
        }
        moved
    }

    /// Something other than the app changed the profile's bookmarks (bookmarks.changed).
    pub fn changed(&mut self, profile: &str) {
        if let Some(state) = self.engines.get_mut(profile).filter(|s| s.shadow.is_some()) {
            state.need_read = true;
        }
    }

    /// The store changed: a new profile is read, the store's edits go to Chrome. Then what to ask of Chrome now.
    pub fn jobs(&mut self, b: &Browser) -> Vec<Job> {
        if !self.started {
            return Vec::new();
        }
        if let Move::Moving { left, busy } = &mut self.moving {
            if *busy {
                return Vec::new();
            }
            *busy = true;
            return left
                .pop_front()
                .map(|(profile, ops)| Job::Move { profile, ops })
                .into_iter()
                .collect();
        }
        let profiles: HashSet<&str> = b.space_engine_profiles().collect();
        let changed = self.seen_rev != Some(b.bookmarks.rev());
        self.seen_rev = Some(b.bookmarks.rev());
        for &profile in &profiles {
            if !self.engines.contains_key(profile) {
                self.engines.insert(profile.to_owned(), Default::default());
            }
        }
        let mut jobs = Vec::new();
        for (profile, state) in &mut self.engines {
            if !profiles.contains(profile.as_str()) {
                continue;
            }
            if changed && state.shadow.is_some() {
                state.need_push = true;
                self.cache_due = true;
            }
            if state.busy {
                continue;
            }
            if state.shadow.is_none() {
                state.need_read = true;
            }
            if state.need_read {
                state.need_read = false;
                state.need_push = false;
                state.busy = true;
                jobs.push(Job::Read {
                    profile: profile.clone(),
                });
                continue;
            }
            if !state.need_push {
                continue;
            }
            state.need_push = false;
            let Some(shadow) = &state.shadow else {
                continue;
            };
            let desired = flat_from_store(&b.bookmarks, profile);
            if desired.nodes.is_empty() {
                continue;
            }
            let ops = bookmark_ops(shadow, &desired, profile);
            if ops.is_empty() {
                continue;
            }
            state.busy = true;
            state.pending = Some(desired);
            jobs.push(Job::Apply {
                profile: profile.clone(),
                ops,
            });
        }
        jobs
    }

    /// Chrome's tree arrived (None: the read failed): it shows, with the store's edits since the last confirmed tree
    /// made again on it; those edits are the job that follows, if any.
    pub fn read_done(
        &mut self,
        b: &mut Browser,
        profile: &str,
        tree: Option<&Value>,
    ) -> Option<Job> {
        let state = self.engines.entry(profile.to_owned()).or_default();
        let Some(fetched) = tree.and_then(|t| flat_from_engine(t, profile)) else {
            state.busy = false;
            // Asked again: Chrome's change and the edits waiting on this read still have to meet.
            state.need_read = true;
            return None;
        };
        let roots = root_ids_for(profile);
        let ready = !matches!(self.moving, Move::Kept);
        let was_from_cache = std::mem::take(&mut state.from_cache);
        let old_shadow = state.shadow.take();
        let old_shown = state.shown.take();

        // Before the first read the store had only the cache, so anything else is a launch edit.
        // Check directly against the store first so unchanged startups skip cloning `base`,
        // materializing `desired`, and running `bookmark_ops` twice.
        let base_ref = old_shadow.as_ref().or(old_shown.as_ref());
        let store_matches_base =
            base_ref.is_some_and(|base| store_matches_flat(&b.bookmarks, base, &roots));

        let (desired, edits) = if store_matches_base {
            (None, Vec::new())
        } else {
            let empty_base;
            let base = match base_ref {
                Some(base) => base,
                None => {
                    let mut empty = Bookmarks::default();
                    empty.engine_roots("", profile);
                    empty_base = flat_from_store(&empty, profile);
                    &empty_base
                }
            };
            let desired = flat_from_store(&b.bookmarks, profile);
            let edits = bookmark_ops(base, &desired, profile);
            (Some(desired), edits)
        };

        if edits.is_empty() {
            // No local edits: merged == fetched, so nothing needs to be sent back to Chrome.
            let store_matches_fetched = store_matches_flat(&b.bookmarks, &fetched, &roots);
            if store_matches_fetched {
                if mark_roots_ready(b, profile, &roots, ready) {
                    b.bookmarks.mark_changed();
                }
            } else {
                // Sync may use a tree only once the old file is in Chrome: before, its bookmarks would read as deleted.
                adopt(b, profile, &fetched, ready);
            }
            let cache_matches = if store_matches_base && store_matches_fetched {
                old_shadow.is_some() || was_from_cache
            } else if let Some(prev) = old_shadow.as_ref() {
                same_adopted_tree(prev, &fetched, &roots)
            } else {
                was_from_cache
                    && old_shown
                        .as_ref()
                        .is_some_and(|shown| same_adopted_tree(shown, &fetched, &roots))
            };
            if !cache_matches {
                self.cache_due = true;
            }
            state.shadow = Some(fetched);
            self.seen_rev = Some(b.bookmarks.rev());
            state.busy = false;
            return None;
        }

        let desired = desired.expect("non-empty edits always materialized desired");
        let merged = rebase_ops(&fetched, &desired, &edits, profile);
        let ops = bookmark_ops(&fetched, &merged, profile);
        let cache_matches = if let Some(prev) = old_shadow.as_ref() {
            same_adopted_tree(prev, &merged, &roots)
        } else {
            was_from_cache
                && old_shown
                    .as_ref()
                    .is_some_and(|shown| same_adopted_tree(shown, &merged, &roots))
        };
        if !cache_matches {
            self.cache_due = true;
        }
        state.shadow = Some(fetched);
        // Sync may use a tree only once the old file is in Chrome: before, its bookmarks would read as deleted.
        if store_matches_flat(&b.bookmarks, &merged, &roots) {
            if mark_roots_ready(b, profile, &roots, ready) {
                b.bookmarks.mark_changed();
            }
        } else {
            adopt(b, profile, &merged, ready);
        }
        self.seen_rev = Some(b.bookmarks.rev());
        if ops.is_empty() {
            state.busy = false;
            return None;
        }
        state.pending = Some(merged);
        Some(Job::Apply {
            profile: profile.to_owned(),
            ops,
        })
    }

    /// Chrome answered an apply: true when it applied every op (else its tree has changed, and is read again).
    pub fn apply_done(&mut self, profile: &str, ok: bool) {
        let Some(state) = self.engines.get_mut(profile) else {
            return;
        };
        state.busy = false;
        let pending = state.pending.take();
        if ok {
            state.shadow = pending.or(state.shadow.take());
        } else {
            state.need_read = true;
        }
    }

    /// The cache to write when the trees changed since the last write: the trees Chrome confirmed, as the store shows
    /// them (with icons).
    pub fn take_cache(&mut self, b: &Browser) -> Option<String> {
        if !std::mem::take(&mut self.cache_due) {
            return None;
        }
        let profiles = b.engine_profiles();
        let trees: IndexMap<String, Vec<BookmarkNode>> = self
            .engines
            .iter()
            .filter(|(p, s)| s.shadow.is_some() && profiles.contains(p))
            .map(|(p, _)| {
                let nodes = flat_from_store(&b.bookmarks, p)
                    .nodes
                    .keys()
                    .filter_map(|id| b.bookmarks.nodes.get(id).cloned())
                    .collect();
                (p.clone(), nodes)
            })
            .collect();
        serde_json::to_string(&CacheDoc { version: 1, trees }).ok()
    }

    /// Whether the cache was read and Chrome asked for the trees.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Serialize writes to the cache's single staging file. True if this save queued behind another.
    pub fn write_cache(
        &mut self,
        b: &Browser,
        dir: &DataDir,
    ) -> Result<bool, bay_state::DocumentError> {
        let Some(json) = self.take_cache(b) else {
            return Ok(false);
        };
        if self.cache_writer.is_none() {
            self.cache_writer = Writer::start(dir.clone(), CACHE_FILE, retry_after);
        }
        if let Some(writer) = &self.cache_writer {
            return Ok(writer.send(json));
        }
        self.save_cache_now(dir, &json)?;
        Ok(false)
    }

    fn save_cache_now(
        &mut self,
        dir: &DataDir,
        json: &str,
    ) -> Result<(), bay_state::DocumentError> {
        dir.write(CACHE_FILE, json)
            .inspect_err(|_| self.cache_due = true)
    }

    /// Quit must drain an earlier timed save even when no newer edit is pending.
    pub fn flush_cache(
        &mut self,
        b: &Browser,
        dir: &DataDir,
    ) -> Result<(), bay_state::DocumentError> {
        if let Some(writer) = &self.cache_writer {
            self.cache_due |= writer.settle();
        }
        if let Some(json) = self.take_cache(b) {
            self.save_cache_now(dir, &json)?;
        }
        Ok(())
    }

    /// Whether the trees changed since the cache was last written.
    pub fn cache_due(&self) -> bool {
        self.cache_due
    }
}
