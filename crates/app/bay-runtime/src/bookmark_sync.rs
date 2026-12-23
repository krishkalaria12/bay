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
use crate::saver::Writer;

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
        let kids: Vec<&Value> = node
            .get("c")
            .and_then(Value::as_array)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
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
    let mut parent_of: HashMap<String, Option<String>> = from
        .nodes
        .iter()
        .map(|(id, n)| (id.clone(), n.parent.clone()))
        .collect();
    let mut kids: HashMap<String, Vec<String>> = from.children.clone();
    let mut ops = Vec::new();
    let mut queue: std::collections::VecDeque<String> =
        [roots.bar.clone(), roots.other.clone()].into();
    while let Some(folder) = queue.pop_front() {
        kids.entry(folder.clone()).or_default();
        let wanted = to.children.get(&folder).cloned().unwrap_or_default();
        for (index, id) in wanted.iter().enumerate() {
            let Some(node) = to.nodes.get(id) else {
                continue;
            };
            let was = from.nodes.get(id);
            if !parent_of.contains_key(id) {
                ops.push(BookmarkOp::Add {
                    id: id.clone(),
                    k: if node.folder { "f" } else { "u" }.to_owned(),
                    t: node.title.clone(),
                    u: node.url.clone(),
                    a: node.added_at,
                    key: node.key.clone(),
                    parent: op_parent(&roots, &folder),
                    index: Some(index),
                    if_absent: false,
                });
                let current = kids.entry(folder.clone()).or_default();
                current.insert(index.min(current.len()), id.clone());
                parent_of.insert(id.clone(), Some(folder.clone()));
                if node.folder {
                    kids.insert(id.clone(), Vec::new());
                }
            } else {
                let at = kids
                    .get(&folder)
                    .and_then(|c| c.iter().position(|x| x == id));
                let old_parent = parent_of.get(id).cloned().flatten();
                if old_parent.as_deref() != Some(folder.as_str()) || at != Some(index) {
                    if let Some(old) = old_parent.as_ref().and_then(|p| kids.get_mut(p))
                        && let Some(i) = old.iter().position(|x| x == id)
                    {
                        old.remove(i);
                    }
                    let current = kids.entry(folder.clone()).or_default();
                    current.insert(index.min(current.len()), id.clone());
                    parent_of.insert(id.clone(), Some(folder.clone()));
                    ops.push(BookmarkOp::Move {
                        id: id.clone(),
                        parent: op_parent(&roots, &folder),
                        index,
                    });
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
                queue.push_back(id.clone());
            }
        }
    }
    for (id, n) in &from.nodes {
        if to.nodes.contains_key(id) || n.parent.is_none() {
            continue;
        }
        let mut under = false;
        let mut at = parent_of.get(id).cloned().flatten();
        while let Some(p) = at {
            if !to.nodes.contains_key(&p) {
                under = true;
            }
            at = parent_of.get(&p).cloned().flatten();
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

/// `apply_ops`, and whether every op applied (Chrome's `skipped` is 0).
pub fn apply_ops_counted(tree: &Flat, ops: &[BookmarkOp], engine: &str) -> (Flat, bool) {
    let roots = root_ids_for(engine);
    let mut flat = tree.clone();
    let detach = |flat: &mut Flat, id: &str| {
        let parent = flat.nodes.get(id).and_then(|n| n.parent.clone());
        if let Some(list) = parent.and_then(|p| flat.children.get_mut(&p))
            && let Some(i) = list.iter().position(|x| x == id)
        {
            list.remove(i);
        }
    };
    let attach = |flat: &mut Flat, id: &str, parent: &str, index: Option<usize>| {
        let list = flat.children.entry(parent.to_owned()).or_default();
        let at = index.unwrap_or(list.len()).min(list.len());
        list.insert(at, id.to_owned());
        if let Some(n) = flat.nodes.get_mut(id) {
            n.parent = Some(parent.to_owned());
        }
    };
    let inside = |flat: &Flat, id: &str, of: &str| {
        let mut at = Some(of.to_owned());
        while let Some(a) = at {
            if a == id {
                return true;
            }
            at = flat.nodes.get(&a).and_then(|n| n.parent.clone());
        }
        false
    };
    for op in ops {
        match op {
            BookmarkOp::Remove { id } => {
                if flat.nodes.get(id).is_none_or(|n| n.parent.is_none()) {
                    return (flat, false);
                }
                detach(&mut flat, id);
                let mut stack = vec![id.clone()];
                while let Some(d) = stack.pop() {
                    if let Some(kids) = flat.children.remove(&d) {
                        stack.extend(kids);
                    }
                    flat.nodes.shift_remove(&d);
                }
            }
            BookmarkOp::Update { id, t, u } => {
                let Some(node) = flat.nodes.get_mut(id).filter(|n| n.parent.is_some()) else {
                    return (flat, false);
                };
                if let Some(t) = t {
                    node.title.clone_from(t);
                }
                if let Some(u) = u.as_ref().filter(|u| !node.folder && keeps_url(u)) {
                    node.url = Some(u.clone());
                }
            }
            BookmarkOp::Move { id, parent, index } => {
                let parent = flat_parent(&roots, parent);
                if !flat.nodes.get(&parent).is_some_and(|n| n.folder)
                    || flat.nodes.get(id).is_none_or(|n| n.parent.is_none())
                    || inside(&flat, id, &parent)
                {
                    return (flat, false);
                }
                detach(&mut flat, id);
                attach(&mut flat, id, &parent, Some(*index));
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
                let parent = flat_parent(&roots, parent);
                if !flat.nodes.get(&parent).is_some_and(|n| n.folder) {
                    return (flat, false);
                }
                let exists = flat.nodes.contains_key(id);
                if exists && *if_absent {
                    continue;
                }
                if exists {
                    if flat.nodes.get(id).is_none_or(|n| n.parent.is_none())
                        || inside(&flat, id, &parent)
                    {
                        return (flat, false);
                    }
                    detach(&mut flat, id);
                    attach(&mut flat, id, &parent, *index);
                    if let Some(node) = flat.nodes.get_mut(id) {
                        node.title.clone_from(t);
                        if let Some(u) = u.as_ref().filter(|u| !node.folder && keeps_url(u)) {
                            node.url = Some(u.clone());
                        }
                    }
                    continue;
                }
                // Chrome drops an add whose URL it can't keep, and goes on.
                let folder = k == "f";
                if !folder && !keeps_url(u.as_deref().unwrap_or_default()) {
                    continue;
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
                attach(&mut flat, id, &parent, *index);
            }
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
    fn restore_folder(flat: &mut Flat, desired: &Flat, id: &str, engine: &str) -> bool {
        if let Some(node) = flat.nodes.get(id) {
            return node.folder;
        }
        let Some(node) = desired.nodes.get(id).filter(|node| node.folder) else {
            return false;
        };
        let Some(parent) = node.parent.as_deref() else {
            return false;
        };
        if !restore_folder(flat, desired, parent, engine) {
            return false;
        }
        let op = BookmarkOp::Add {
            id: id.to_owned(),
            k: "f".into(),
            t: node.title.clone(),
            u: None,
            a: node.added_at,
            key: node.key.clone(),
            parent: op_parent(&root_ids_for(engine), parent),
            index: None,
            if_absent: true,
        };
        let (next, applied) = apply_ops_counted(flat, &[op], engine);
        *flat = next;
        applied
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
            if !restore_folder(&mut flat, desired, &parent, engine) {
                continue;
            }
        }
        let (next, applied) = apply_ops_counted(&flat, std::slice::from_ref(op), engine);
        if applied {
            flat = next;
        }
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

/// Puts a tree in the store (adopt): the engine's subtree is replaced; icons the store knew stay. `ready`: the spaces
/// using it count as read from Chrome.
pub fn adopt(b: &mut Browser, engine: &str, flat: &Flat, ready: bool) {
    let roots = root_ids_for(engine);
    let old = flat_from_store(&b.bookmarks, engine);
    let mut favicons: HashMap<String, Option<String>> = HashMap::new();
    for id in old.nodes.keys() {
        if let Some(BookmarkNode::Url { favicon, .. }) = b.bookmarks.nodes.shift_remove(id) {
            favicons.insert(id.clone(), favicon);
        }
    }
    for (id, n) in &flat.nodes {
        let node = if n.folder {
            let title = if *id == roots.bar {
                "Bookmarks Bar".to_owned()
            } else if *id == roots.other {
                "Other Bookmarks".to_owned()
            } else {
                n.title.clone()
            };
            BookmarkNode::Folder {
                id: id.clone(),
                parent_id: n.parent.clone(),
                title,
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
                favicon: favicons.remove(id).flatten(),
                added_at: JsNumber(n.added_at),
                sync_key: n.key.clone(),
            }
        };
        b.bookmarks.nodes.insert(id.clone(), node);
    }
    for space in spaces_using(b, engine) {
        b.bookmarks.roots.insert(space.clone(), roots.clone());
        if ready {
            b.bookmarks_ready.insert(space);
        }
    }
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
    /// What the store showed before the first read (the cache): the base the launch's edits are made against.
    shown: Option<Flat>,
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
            self.engines.entry(engine).or_default().shown = Some(flat);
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
            return None;
        };
        // Before the first read the store had only the cache, so the rest are edits (made at launch).
        let base = state
            .shadow
            .clone()
            .or_else(|| state.shown.clone())
            .unwrap_or_else(|| {
                let mut empty = Bookmarks::default();
                empty.engine_roots("", profile);
                flat_from_store(&empty, profile)
            });
        let desired = flat_from_store(&b.bookmarks, profile);
        let edits = bookmark_ops(&base, &desired, profile);
        let merged = if edits.is_empty() {
            fetched.clone()
        } else {
            rebase_ops(&fetched, &desired, &edits, profile)
        };
        let ops = bookmark_ops(&fetched, &merged, profile);
        state.shadow = Some(fetched);
        state.shown = None;
        // Sync may use a tree only once the old file is in Chrome: before, its bookmarks would read as deleted.
        adopt(b, profile, &merged, !matches!(self.moving, Move::Kept));
        self.seen_rev = Some(b.bookmarks.rev());
        self.cache_due = true;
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
            self.cache_writer = Writer::start(dir.clone(), CACHE_FILE, "bay-bookmarks-cache");
        }
        let json = if let Some(writer) = &self.cache_writer {
            match writer.send(json) {
                Ok(queued) => return Ok(queued),
                Err(json) => json,
            }
        } else {
            json
        };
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
            writer.wait();
            self.cache_due |= writer.failed();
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
