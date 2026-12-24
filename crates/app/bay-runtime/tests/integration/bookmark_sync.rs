//! Chrome's bookmarks and the store's tree kept alike (lib/bookmarkService.test.mjs, store/bookmarks.test.mjs), against
//! a stand-in Chrome that applies ops as nn_bookmarks_apply does.

use std::cell::Cell;

use bay_runtime::bookmark_sync::{
    BookmarkSync, CACHE_FILE, Flat, Job, apply_ops, apply_ops_counted, flat_from_store, read_cache,
};
use bay_state::Browser;
use bay_state::store::{BookmarkNode, Clock, CreateWindow, root_ids_for};
use serde_json::{Value, json};

fn browser() -> (Browser, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow::default());
    let space = b.windows[&w].space_id.clone();
    (b, space)
}

/// Chrome's side: its tree, and the ops it was sent.
struct Chrome {
    tree: Flat,
    sent: Vec<Job>,
    refuses_moves: bool,
}

impl Chrome {
    fn new(profile: &str) -> Self {
        let mut empty = bay_state::store::Bookmarks::default();
        empty.engine_roots("x", profile);
        Self {
            tree: flat_from_store(&empty, profile),
            sent: Vec::new(),
            refuses_moves: false,
        }
    }

    fn json(&self, profile: &str) -> Value {
        let roots = root_ids_for(profile);
        fn node(tree: &Flat, id: &str, out_id: &str) -> Value {
            let n = &tree.nodes[id];
            if n.folder {
                let kids: Vec<Value> = tree.children[id].iter().map(|c| node(tree, c, c)).collect();
                json!({"id": out_id, "k": "f", "t": n.title, "a": n.added_at, "c": kids})
            } else {
                json!({"id": out_id, "k": "u", "t": n.title, "u": n.url, "a": n.added_at})
            }
        }
        json!({"bar": node(&self.tree, &roots.bar, "bar"), "other": node(&self.tree, &roots.other, "other")})
    }

    /// Runs the jobs as the app does, answering each, until nothing is asked.
    fn run(&mut self, sync: &mut BookmarkSync, b: &mut Browser, profile: &str) {
        for _ in 0..10 {
            let jobs = sync.jobs(b);
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                self.answer(sync, b, profile, job);
            }
        }
        panic!("the sync kept asking");
    }

    fn answer(&mut self, sync: &mut BookmarkSync, b: &mut Browser, profile: &str, job: Job) {
        self.sent.push(job.clone());
        match job {
            Job::Read { .. } => {
                let tree = self.json(profile);
                if let Some(next) = sync.read_done(b, profile, Some(&tree)) {
                    self.answer(sync, b, profile, next);
                }
            }
            Job::Apply { ops, .. } => {
                let (tree, ok) = apply_ops_counted(&self.tree, &ops, profile);
                self.tree = tree;
                sync.apply_done(profile, ok);
            }
            Job::Move { ops, .. } => {
                let (tree, ok) = apply_ops_counted(&self.tree, &ops, profile);
                if !self.refuses_moves {
                    self.tree = tree;
                }
                sync.move_done(ok && !self.refuses_moves);
            }
        }
    }
}

/// A tree as "title=url" for a link and {title: [...]} for a folder.
fn shape(tree: &Flat, id: &str) -> Value {
    let n = &tree.nodes[id];
    if n.folder {
        json!({ n.title.clone(): tree.children[id].iter().map(|c| shape(tree, c)).collect::<Vec<_>>() })
    } else {
        json!(format!("{}={}", n.title, n.url.clone().unwrap_or_default()))
    }
}

fn same(chrome: &Chrome, b: &Browser, profile: &str) {
    let roots = root_ids_for(profile);
    let store = flat_from_store(&b.bookmarks, profile);
    // Chrome's roots are titled by Chrome; the store names them as the app does.
    for root in [&roots.bar, &roots.other] {
        let a = shape(&chrome.tree, root);
        let s = shape(&store, root);
        assert_eq!(
            a.as_object().unwrap().values().next(),
            s.as_object().unwrap().values().next()
        );
    }
}

#[test]
fn a_read_shows_chromes_tree() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let roots = root_ids_for(&profile);
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(json!({"op": "add", "id": "a", "k": "u", "t": "A", "u": "https://a.example/", "a": 1, "parent": "bar"})).unwrap()],
        &profile,
    );
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    assert!(matches!(&b.bookmarks.nodes["a"], BookmarkNode::Url { title, .. } if title == "A"));
    assert_eq!(b.bookmarks.roots[&space], roots);
    assert!(b.bookmarks_ready.contains(&space));
}

#[test]
fn invalid_move_destinations_leave_bookmarks_in_their_original_folder() {
    let (mut b, space) = browser();
    let source = b.add_bookmark(
        &space,
        "https://source.example/",
        "Source",
        None,
        None,
        None,
    );
    let other = b.add_bookmark(&space, "https://other.example/", "Other", None, None, None);
    let folder = b.add_bookmark_folder(&space, "Removed destination", None, None);
    b.remove_bookmark(&folder);
    let before = b.bookmarks.clone();
    for destination in [&folder, &other] {
        b.move_bookmark(&source, destination, None);
        assert_eq!(b.bookmarks, before);
        assert_eq!(b.bookmarks.rev(), before.rev());
    }
}

#[test]
fn the_stores_edits_go_to_chrome_and_an_extensions_come_back() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);

    let a = b.add_bookmark(&space, "https://a.example/", "A", None, None, None);
    let f = b.add_bookmark_folder(&space, "F", None, None);
    let g = b.add_bookmark_folder(&space, "G", Some(&f), None);
    let bb = b.add_bookmark(&space, "https://b.example/", "B", None, Some(&g), None);
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);

    let other = b.bookmarks.roots[&space].other.clone();
    let bar = b.bookmarks.roots[&space].bar.clone();
    b.move_bookmark(&a, &f, Some(0));
    b.move_bookmark(&g, &other, None);
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);

    // A folder deleted with a link moved out of it first.
    b.move_bookmark(&a, &bar, Some(0));
    b.remove_bookmark(&f);
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);

    // Undo puts the same ids back.
    let removed = b.remove_bookmarks(std::slice::from_ref(&g));
    chrome.run(&mut sync, &mut b, &profile);
    b.restore_bookmarks(&removed);
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);
    assert!(chrome.tree.nodes.contains_key(&bb), "ids are Chrome's");

    // An extension adds a bookmark: it shows in the store, and nothing echoes back.
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(
            json!({"op": "add", "id": "ext", "k": "u", "t": "Ext", "u": "https://ext.example/", "a": 1, "parent": "bar", "index": 1}),
        )
        .unwrap()],
        &profile,
    );
    sync.changed(&profile);
    let sent = chrome.sent.len();
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);
    assert!(b.bookmarks.nodes.contains_key("ext"));
    assert_eq!(chrome.sent.len(), sent + 1, "a read, and nothing sent back");
}

#[test]
fn an_edit_made_before_chromes_tree_is_read_reaches_chrome_and_stays() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(
            json!({"op": "add", "id": "c1", "k": "u", "t": "In Chrome", "u": "https://chrome.example/", "a": 1, "parent": "bar"}),
        )
        .unwrap()],
        &profile,
    );
    b.add_bookmark(&space, "https://early.example/", "Early", None, None, None);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    let roots = root_ids_for(&profile);
    assert_eq!(
        shape(&chrome.tree, &roots.bar),
        json!({"Bookmarks Bar": ["Early=https://early.example/", "In Chrome=https://chrome.example/"]})
    );
    same(&chrome, &b, &profile);
}

#[test]
fn the_cache_shows_until_chromes_tree_loads_and_isnt_written_back() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let roots = root_ids_for(&profile);
    let mut chrome = Chrome::new(&profile);
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(json!({"op": "add", "id": "now", "k": "u", "t": "Now", "u": "https://now.example/", "a": 1, "parent": "bar"}))
            .unwrap()],
        &profile,
    );
    let node = |id: &str, parent: Option<&str>, extra: Value| {
        let mut n = json!({"id": id, "parentId": parent, "addedAt": 1});
        n.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        n
    };
    let cache = json!({"version": 1, "trees": {profile.clone(): [
        node(&roots.bar, None, json!({"kind": "folder", "title": "Bookmarks Bar", "children": ["gone"]})),
        node(&roots.other, None, json!({"kind": "folder", "title": "Other Bookmarks", "children": []})),
        node("gone", Some(&roots.bar), json!({"kind": "url", "title": "Deleted since", "url": "https://gone.example/", "favicon": null})),
    ]}})
    .to_string();
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, Some(&cache));
    assert!(
        b.bookmarks.nodes.contains_key("gone"),
        "the cache shows at once"
    );
    assert!(
        !b.bookmarks_ready.contains(&space),
        "sync waits for Chrome's tree"
    );
    chrome.run(&mut sync, &mut b, &profile);
    same(&chrome, &b, &profile);
    assert!(
        !chrome.tree.nodes.contains_key("gone"),
        "the cache's stale bookmark isn't written back"
    );
    let written = sync.take_cache(&b).expect("the trees changed");
    assert!(written.contains("https://now.example/") && !written.contains("gone.example"));
}

#[test]
fn quitting_drains_queued_cache_writes_and_keeps_the_latest_tree() {
    let folder = tempfile::tempdir().unwrap();
    let dir = bay_state::DataDir::new(folder.path());
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    for i in 0..8 {
        b.add_bookmark(
            &space,
            &format!("https://site.example/{i}"),
            "Site",
            None,
            None,
            None,
        );
        chrome.run(&mut sync, &mut b, &profile);
        sync.write_cache(&b, &dir).unwrap();
    }
    assert!(!sync.cache_due());
    sync.flush_cache(&b, &dir).unwrap();
    let read = || read_cache(dir.read(CACHE_FILE).unwrap().as_deref());
    assert_eq!(read()[&profile], flat_from_store(&b.bookmarks, &profile));

    b.add_bookmark(&space, "https://last.example/", "Last", None, None, None);
    chrome.run(&mut sync, &mut b, &profile);
    sync.flush_cache(&b, &dir).unwrap();
    assert_eq!(read()[&profile], flat_from_store(&b.bookmarks, &profile));
}

#[test]
fn a_failed_background_cache_write_is_retried_even_without_another_edit() {
    let folder = tempfile::tempdir().unwrap();
    let dir = bay_state::DataDir::new(folder.path());
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    Chrome::new(&profile).run(&mut sync, &mut b, &profile);

    // Block the atomic rename for both the worker and the first quit attempt.
    let path = dir.path(CACHE_FILE).unwrap();
    std::fs::create_dir(&path).unwrap();
    sync.write_cache(&b, &dir).unwrap();
    assert!(!sync.cache_due());
    assert!(sync.flush_cache(&b, &dir).is_err());
    assert!(sync.cache_due());

    std::fs::remove_dir(path).unwrap();
    sync.flush_cache(&b, &dir).unwrap();
    assert!(!sync.cache_due());
    let trees = read_cache(dir.read(CACHE_FILE).unwrap().as_deref());
    assert_eq!(trees[&profile], flat_from_store(&b.bookmarks, &profile));
}

#[test]
fn a_conflicting_update_does_not_discard_later_local_additions() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    let a = b.add_bookmark(&space, "https://a.example/", "A", None, None, None);
    chrome.run(&mut sync, &mut b, &profile);

    b.update_bookmark(&a, Some("Renamed locally".into()), None, None);
    let y = b.add_bookmark(&space, "https://y.example/", "Y", None, None, Some(1));
    chrome.tree = apply_ops(
        &chrome.tree,
        &[
            serde_json::from_value(json!({"op": "remove", "id": a})).unwrap(),
            serde_json::from_value(json!({"op": "add", "id": "external", "k": "u", "t": "External", "u": "https://external.example/", "a": 1, "parent": "bar"})).unwrap(),
        ],
        &profile,
    );
    sync.changed(&profile);
    chrome.run(&mut sync, &mut b, &profile);
    assert!(
        !b.bookmarks.nodes.contains_key(&a),
        "external deletion wins over a stale rename"
    );
    assert!(
        b.bookmarks.nodes.contains_key(&y),
        "the unrelated local addition survives"
    );
    assert!(b.bookmarks.nodes.contains_key("external"));
    same(&chrome, &b, &profile);
}

#[test]
fn a_local_addition_restores_only_its_missing_parent_folders() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    let folder = b.add_bookmark_folder(&space, "Folder", None, None);
    let old = b.add_bookmark(
        &space,
        "https://old.example/",
        "Old",
        None,
        Some(&folder),
        None,
    );
    chrome.run(&mut sync, &mut b, &profile);
    let added = b.add_bookmark(
        &space,
        "https://new.example/",
        "New",
        None,
        Some(&folder),
        None,
    );
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(json!({"op": "remove", "id": folder})).unwrap()],
        &profile,
    );
    sync.changed(&profile);
    chrome.run(&mut sync, &mut b, &profile);
    assert!(b.bookmarks.nodes.contains_key(&folder));
    assert!(b.bookmarks.nodes.contains_key(&added));
    assert!(
        !b.bookmarks.nodes.contains_key(&old),
        "unmodified remotely deleted children stay deleted"
    );
    same(&chrome, &b, &profile);
}

#[test]
fn external_moves_cannot_make_a_local_folder_removal_delete_retained_bookmarks() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    let kept = b.add_bookmark(&space, "https://kept.example/", "Kept", None, None, None);
    let folder = b.add_bookmark_folder(&space, "Empty locally", None, None);
    chrome.run(&mut sync, &mut b, &profile);
    b.remove_bookmark(&folder);
    chrome.tree = apply_ops(
        &chrome.tree,
        &[
            serde_json::from_value(json!({"op": "move", "id": kept, "parent": folder, "index": 0}))
                .unwrap(),
        ],
        &profile,
    );
    sync.changed(&profile);
    chrome.run(&mut sync, &mut b, &profile);
    assert!(b.bookmarks.nodes.contains_key(&kept));
    assert!(chrome.tree.nodes.contains_key(&kept));
    same(&chrome, &b, &profile);
}

#[test]
fn ops_chrome_cant_apply_stop_there_and_nothing_kept_is_removed() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);
    let bf = b.add_bookmark_folder(&space, "B", None, None);
    let f = b.add_bookmark_folder(&space, "F", None, None);
    let a = b.add_bookmark_folder(&space, "A", Some(&f), None);
    chrome.run(&mut sync, &mut b, &profile);
    // An extension puts B inside A; before the app hears of it, the app moves A into B and deletes F.
    chrome.tree = apply_ops(
        &chrome.tree,
        &[bay_runtime::bookmark_sync::BookmarkOp::Move {
            id: bf.clone(),
            parent: a.clone(),
            index: 0,
        }],
        &profile,
    );
    b.move_bookmark(&a, &bf, Some(0));
    let added = b.add_bookmark(
        &space,
        "https://unrelated.example/",
        "Unrelated",
        None,
        None,
        None,
    );
    b.remove_bookmark(&f);
    chrome.run(&mut sync, &mut b, &profile);
    sync.changed(&profile);
    chrome.run(&mut sync, &mut b, &profile);
    assert!(
        chrome.tree.nodes.contains_key(&a) && chrome.tree.nodes.contains_key(&bf),
        "A and B are still in Chrome"
    );
    assert!(
        chrome.tree.nodes.contains_key(&added),
        "an unrelated addition survives the move conflict"
    );
    same(&chrome, &b, &profile);
}

/// The bookmarks.json an older Bay left, for `space`.
fn old_file(space: &str) -> String {
    json!({"version": 2, "bookmarks": {
        "roots": {space: {"bar": "bm-bar", "other": "bm-other"}},
        "nodes": {
            "bm-bar": {"id": "bm-bar", "parentId": null, "kind": "folder", "title": "Bookmarks Bar", "children": ["bm-f", "bm-bad"], "addedAt": 1},
            "bm-other": {"id": "bm-other", "parentId": null, "kind": "folder", "title": "Other Bookmarks", "children": [], "addedAt": 1},
            "bm-f": {"id": "bm-f", "parentId": "bm-bar", "kind": "folder", "title": "F", "children": ["bm-a"], "addedAt": 2},
            "bm-a": {"id": "bm-a", "parentId": "bm-f", "kind": "url", "title": "A", "url": "https://a.example/", "favicon": null, "addedAt": 3},
            "bm-bad": {"id": "bm-bad", "parentId": "bm-bar", "kind": "url", "title": "Bad", "url": "nowhere", "favicon": null, "addedAt": 4},
        },
    }})
    .to_string()
}

#[test]
fn the_old_bookmarks_file_moves_into_chrome_before_anything_is_read() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let (mut chrome, mut sync) = (Chrome::new(&profile), BookmarkSync::default());
    sync.start(&mut b, None);
    sync.move_in(&mut b, &old_file(&space));
    assert!(
        b.bookmarks.nodes.values().any(
            |n| matches!(n, bay_state::store::BookmarkNode::Url { title, .. } if title == "A")
        ),
        "the old file shows at once"
    );
    assert!(!b.bookmarks_ready.contains(&space) && !sync.take_moved());
    chrome.run(&mut sync, &mut b, &profile);
    assert!(
        matches!(chrome.sent[0], Job::Move { .. }) && matches!(chrome.sent[1], Job::Read { .. })
    );
    let id = bay_state::store::bookmark_uuid_for("bm-a");
    assert_eq!(chrome.tree.nodes[&id].key.as_deref(), Some("bm-a"));
    assert_eq!(
        shape(&chrome.tree, &root_ids_for(&profile).bar),
        json!({"Bookmarks Bar": [{"F": ["A=https://a.example/"]}]})
    );
    same(&chrome, &b, &profile);
    assert!(b.bookmarks_ready.contains(&space));
    assert!(
        sync.take_moved() && !sync.take_moved(),
        "the file goes once"
    );
}

#[test]
fn a_move_chrome_refuses_keeps_the_file_and_sync_waits() {
    for file in [None, Some("{broken")] {
        let (mut b, space) = browser();
        let profile = b.engine_profile(&space);
        let (mut chrome, mut sync) = (Chrome::new(&profile), BookmarkSync::default());
        chrome.refuses_moves = true;
        sync.start(&mut b, None);
        sync.move_in(
            &mut b,
            &file.map_or_else(|| old_file(&space), str::to_owned),
        );
        chrome.run(&mut sync, &mut b, &profile);
        assert!(!sync.take_moved() && !b.bookmarks_ready.contains(&space));
    }
}
