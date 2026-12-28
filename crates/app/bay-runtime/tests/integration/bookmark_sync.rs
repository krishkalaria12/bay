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

#[test]
fn unchanged_cached_startup_skips_adopt_and_cache_write_and_marks_ready() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let roots = root_ids_for(&profile);
    let mut chrome = Chrome::new(&profile);
    // Chrome often uses lowercase "Bookmarks bar" / "Other bookmarks" titles for roots.
    chrome.tree.nodes.get_mut(&roots.bar).unwrap().title = "Bookmarks bar".into();
    chrome.tree.nodes.get_mut(&roots.other).unwrap().title = "Other bookmarks".into();
    chrome.tree = apply_ops(
        &chrome.tree,
        &[
            serde_json::from_value(json!({"op": "add", "id": "f1", "k": "f", "t": "Work", "a": 2, "parent": "bar"})).unwrap(),
            serde_json::from_value(json!({"op": "add", "id": "u1", "k": "u", "t": "Docs", "u": "https://docs.example/", "a": 3, "parent": "f1"})).unwrap(),
            serde_json::from_value(json!({"op": "add", "id": "u2", "k": "u", "t": "Other", "u": "https://other.example/", "a": 4, "parent": "other"})).unwrap(),
        ],
        &profile,
    );

    let mut trees = serde_json::Map::new();
    trees.insert(
        profile.clone(),
        json!([
            {"id": roots.bar, "parentId": null, "kind": "folder", "title": "Bookmarks Bar", "children": ["f1"], "addedAt": 0},
            {"id": roots.other, "parentId": null, "kind": "folder", "title": "Other Bookmarks", "children": ["u2"], "addedAt": 0},
            {"id": "f1", "parentId": roots.bar, "kind": "folder", "title": "Work", "children": ["u1"], "addedAt": 2},
            {"id": "u1", "parentId": "f1", "kind": "url", "title": "Docs", "url": "https://docs.example/", "favicon": "data:image/png;base64,AAA", "addedAt": 3},
            {"id": "u2", "parentId": roots.other, "kind": "url", "title": "Other", "url": "https://other.example/", "favicon": null, "addedAt": 4},
        ]),
    );
    let cache = json!({"version": 1, "trees": trees}).to_string();

    let mut sync = BookmarkSync::default();
    sync.start(&mut b, Some(&cache));
    assert!(!b.bookmarks_ready.contains(&space));
    // A favicon hydrated on the store node before Chrome answers must stay intact when `adopt` is skipped.
    b.update_bookmark(
        "u1",
        None,
        None,
        Some(Some("data:image/png;base64,AAA".into())),
    );
    let rev_after_cache = b.bookmarks.rev();

    chrome.run(&mut sync, &mut b, &profile);

    assert!(b.bookmarks_ready.contains(&space), "ready flag must be set");
    assert_eq!(
        b.bookmarks.rev(),
        rev_after_cache,
        "unchanged startup should skip rebuilding store nodes and bumping rev"
    );
    assert!(
        !sync.cache_due() && sync.take_cache(&b).is_none(),
        "unchanged cached startup must not schedule a redundant cache write"
    );
    assert!(
        matches!(&b.bookmarks.nodes["u1"], BookmarkNode::Url { favicon: Some(icon), .. } if icon == "data:image/png;base64,AAA"),
        "store favicon stays intact"
    );
    assert_eq!(chrome.sent.len(), 1, "only a single Read, no Apply");
    same(&chrome, &b, &profile);
}

#[test]
fn adopt_replaces_only_target_engine_preserves_favicons_and_other_engine_order() {
    let (mut b, space_a) = browser();
    let space_b = b.create_space("Work", None, None, None, Some("work"));
    let profile_a = b.engine_profile(&space_a);
    let profile_b = b.engine_profile(&space_b);
    assert_ne!(profile_a, profile_b);

    let a1 = b.add_bookmark(
        &space_a,
        "https://a1.example/",
        "A1",
        Some("icon-a1".into()),
        None,
        None,
    );
    let a2 = b.add_bookmark(
        &space_a,
        "https://a2.example/",
        "A2",
        Some("icon-a2".into()),
        None,
        None,
    );
    let b1 = b.add_bookmark(
        &space_b,
        "https://b1.example/",
        "B1",
        Some("icon-b1".into()),
        None,
        None,
    );
    let b2 = b.add_bookmark(
        &space_b,
        "https://b2.example/",
        "B2",
        Some("icon-b2".into()),
        None,
        None,
    );

    let other_keys_before: Vec<String> = b
        .bookmarks
        .nodes
        .keys()
        .filter(|id| *id == &b1 || *id == &b2 || id.ends_with(&format!("@{profile_b}")))
        .cloned()
        .collect();

    // Update profile_a: keep a1 (renamed), remove a2, add a3.
    let mut flat_a = flat_from_store(&b.bookmarks, &profile_a);
    flat_a = apply_ops(
        &flat_a,
        &[
            serde_json::from_value(json!({"op": "update", "id": a1, "t": "A1 Renamed"})).unwrap(),
            serde_json::from_value(json!({"op": "remove", "id": a2})).unwrap(),
            serde_json::from_value(json!({"op": "add", "id": "a3", "k": "u", "t": "A3", "u": "https://a3.example/", "a": 5, "parent": "bar"})).unwrap(),
        ],
        &profile_a,
    );
    bay_runtime::bookmark_sync::adopt(&mut b, &profile_a, &flat_a, true);

    assert!(!b.bookmarks.nodes.contains_key(&a2));
    assert!(b.bookmarks.nodes.contains_key("a3"));
    assert!(matches!(
        &b.bookmarks.nodes[&a1],
        BookmarkNode::Url { title, favicon: Some(icon), .. } if title == "A1 Renamed" && icon == "icon-a1"
    ));
    let other_keys_after: Vec<String> = b
        .bookmarks
        .nodes
        .keys()
        .filter(|id| *id == &b1 || *id == &b2 || id.ends_with(&format!("@{profile_b}")))
        .cloned()
        .collect();
    assert_eq!(
        other_keys_after, other_keys_before,
        "other engine profile nodes must keep their exact order"
    );
    assert!(matches!(
        &b.bookmarks.nodes[&b1],
        BookmarkNode::Url { favicon: Some(icon), .. } if icon == "icon-b1"
    ));
}

#[test]
fn bookmark_ops_handles_large_folder_front_removals_reversals_and_cross_folder_moves() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut ids = Vec::new();
    for i in 0..300usize {
        ids.push(b.add_bookmark(
            &space,
            &format!("https://site.example/{i}"),
            &format!("Item {i}"),
            None,
            None,
            None,
        ));
    }
    let folder = b.add_bookmark_folder(&space, "Target", None, None);
    let from = flat_from_store(&b.bookmarks, &profile);

    // Front removals (first 40), cross-folder moves (next 20 into `folder`), updates, additions,
    // and reversing a remaining slice inside bar.
    b.remove_bookmarks(&ids[..40]);
    for id in &ids[40..60] {
        b.move_bookmark(id, &folder, None);
    }
    for (idx, id) in ids[60..70].iter().enumerate() {
        b.update_bookmark(
            id,
            Some(format!("Updated {idx}")),
            Some(format!("https://updated.example/{idx}")),
            None,
        );
    }
    let bar = b.bookmarks.roots[&space].bar.clone();
    // Reverse ids[70..120] to the front of bar.
    for id in &ids[70..120] {
        b.move_bookmark(id, &bar, Some(0));
    }
    for i in 0..10usize {
        b.add_bookmark(
            &space,
            &format!("https://new.example/{i}"),
            &format!("New {i}"),
            None,
            Some(&folder),
            Some(0),
        );
    }
    let to = flat_from_store(&b.bookmarks, &profile);

    let ops = bay_runtime::bookmark_sync::bookmark_ops(&from, &to, &profile);
    let (applied, ok) = apply_ops_counted(&from, &ops, &profile);
    assert!(ok, "all emitted ops must apply cleanly");
    let roots = root_ids_for(&profile);
    assert_eq!(shape(&applied, &roots.bar), shape(&to, &roots.bar));
    assert_eq!(shape(&applied, &roots.other), shape(&to, &roots.other));
}

#[test]
fn dropped_read_preserves_cached_base_for_retry_with_local_edits() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let roots = root_ids_for(&profile);
    let mut chrome = Chrome::new(&profile);
    chrome.tree = apply_ops(
        &chrome.tree,
        &[serde_json::from_value(json!({"op": "add", "id": "c1", "k": "u", "t": "Cached", "u": "https://cached.example/", "a": 1, "parent": "bar"})).unwrap()],
        &profile,
    );
    let mut trees = serde_json::Map::new();
    trees.insert(
        profile.clone(),
        json!([
            {"id": roots.bar, "parentId": null, "kind": "folder", "title": "Bookmarks Bar", "children": ["c1"], "addedAt": 0},
            {"id": roots.other, "parentId": null, "kind": "folder", "title": "Other Bookmarks", "children": [], "addedAt": 0},
            {"id": "c1", "parentId": roots.bar, "kind": "url", "title": "Cached", "url": "https://cached.example/", "favicon": null, "addedAt": 1},
        ]),
    );
    let cache = json!({"version": 1, "trees": trees}).to_string();

    let mut sync = BookmarkSync::default();
    sync.start(&mut b, Some(&cache));
    let jobs = sync.jobs(&b);
    assert!(matches!(jobs.as_slice(), [Job::Read { .. }]));

    // Local edit while the first read is in flight, then the read fails (`None`).
    let added = b.add_bookmark(
        &space,
        "https://offline.example/",
        "Offline",
        None,
        None,
        None,
    );
    assert!(sync.read_done(&mut b, &profile, None).is_none());
    assert!(!b.bookmarks_ready.contains(&space));
    assert!(b.bookmarks.nodes.contains_key(&added));

    // Next sync cycle retries the read and rebases the local edit onto Chrome.
    chrome.run(&mut sync, &mut b, &profile);
    assert!(b.bookmarks_ready.contains(&space));
    assert!(chrome.tree.nodes.contains_key(&added));
    same(&chrome, &b, &profile);
}

#[test]
fn an_edit_waiting_on_a_failed_read_still_reaches_chrome() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);

    let added = b.add_bookmark(&space, "https://a.example/", "A", None, None, None);
    sync.changed(&profile);
    assert!(matches!(sync.jobs(&b).as_slice(), [Job::Read { .. }]));
    assert!(sync.read_done(&mut b, &profile, None).is_none());

    chrome.run(&mut sync, &mut b, &profile);
    assert!(chrome.tree.nodes.contains_key(&added));
    same(&chrome, &b, &profile);
}

#[test]
fn conflicting_rebase_with_many_local_additions_preserves_all_survivors() {
    let (mut b, space) = browser();
    let profile = b.engine_profile(&space);
    let mut chrome = Chrome::new(&profile);
    let mut sync = BookmarkSync::default();
    sync.start(&mut b, None);
    chrome.run(&mut sync, &mut b, &profile);

    let victim = b.add_bookmark(
        &space,
        "https://victim.example/",
        "Victim",
        None,
        None,
        None,
    );
    chrome.run(&mut sync, &mut b, &profile);

    // Local conflicting rename + 20 unrelated additions while Chrome deletes `victim` and adds `ext`.
    b.update_bookmark(&victim, Some("Stale Rename".into()), None, None);
    let mut survivors = Vec::new();
    for i in 0..20usize {
        survivors.push(b.add_bookmark(
            &space,
            &format!("https://survivor.example/{i}"),
            &format!("Survivor {i}"),
            None,
            None,
            None,
        ));
    }
    chrome.tree = apply_ops(
        &chrome.tree,
        &[
            serde_json::from_value(json!({"op": "remove", "id": victim})).unwrap(),
            serde_json::from_value(json!({"op": "add", "id": "ext", "k": "u", "t": "Ext", "u": "https://ext.example/", "a": 5, "parent": "bar"})).unwrap(),
        ],
        &profile,
    );
    sync.changed(&profile);
    chrome.run(&mut sync, &mut b, &profile);

    assert!(!b.bookmarks.nodes.contains_key(&victim));
    assert!(b.bookmarks.nodes.contains_key("ext"));
    for id in &survivors {
        assert!(b.bookmarks.nodes.contains_key(id));
        assert!(chrome.tree.nodes.contains_key(id));
    }
    same(&chrome, &b, &profile);
}

// 9adafaf9a: rebuild the union of paths needed by edits queued during a read.
#[test]
fn remote_subtree_deletion_restores_exactly_the_branches_with_pending_additions() {
    for mask in 1..16 {
        let (mut b, space) = browser();
        let profile = b.engine_profile(&space);
        let mut chrome = Chrome::new(&profile);
        let mut sync = BookmarkSync::default();
        sync.start(&mut b, None);
        chrome.run(&mut sync, &mut b, &profile);
        let root = b.add_bookmark_folder(&space, "Root", None, None);
        let mut branches = Vec::new();
        for i in 0..4 {
            let branch = b.add_bookmark_folder(&space, &format!("Branch {i}"), Some(&root), None);
            b.add_bookmark(
                &space,
                "https://old.example/",
                "Old",
                None,
                Some(&branch),
                None,
            );
            branches.push(branch);
        }
        chrome.run(&mut sync, &mut b, &profile);
        chrome.tree = apply_ops(&chrome.tree, &[
            serde_json::from_value(json!({"op":"remove","id":root})).unwrap(),
            serde_json::from_value(json!({"op":"add","id":"remote","parent":"bar","k":"u","t":"Remote","u":"https://remote.example/","a":5})).unwrap(),
        ], &profile);
        sync.changed(&profile);
        let [read]: [Job; 1] = sync.jobs(&b).try_into().unwrap();
        assert!(matches!(read, Job::Read { .. }));
        let mut expected = Vec::new();
        for (i, branch) in branches.iter().enumerate() {
            if mask & (1 << i) != 0 {
                let id = b.add_bookmark(
                    &space,
                    &format!("https://new.example/{i}"),
                    "New",
                    None,
                    Some(branch),
                    None,
                );
                expected.push((branch, id));
            }
        }
        chrome.answer(&mut sync, &mut b, &profile, read);
        chrome.run(&mut sync, &mut b, &profile);
        assert!(chrome.tree.nodes.contains_key("remote"));
        assert_eq!(
            chrome.tree.children[&root].len(),
            expected.len(),
            "mask {mask}"
        );
        for (branch, id) in expected {
            assert!(chrome.tree.children[&root].contains(branch));
            assert_eq!(chrome.tree.children[branch], [id]);
        }
        same(&chrome, &b, &profile);
    }
}

// 9dab0de6a: a parseable partial document must never authorize legacy file cleanup.
#[test]
fn incomplete_legacy_envelopes_never_acknowledge_migration() {
    for mask in 0..4 {
        for version in [None, Some(1), Some(2), Some(3)] {
            if mask == 3 && version == Some(2) {
                continue;
            }
            let (mut b, space) = browser();
            let profile = b.engine_profile(&space);
            let mut doc: Value = serde_json::from_str(&old_file(&space)).unwrap();
            if let Some(version) = version {
                doc["version"] = json!(version);
            } else {
                doc.as_object_mut().unwrap().remove("version");
            }
            for (bit, key) in [(1, "nodes"), (2, "roots")] {
                if mask & bit == 0 {
                    doc["bookmarks"].as_object_mut().unwrap().remove(key);
                }
            }
            let mut sync = BookmarkSync::default();
            sync.start(&mut b, None);
            sync.move_in(&mut b, &doc.to_string());
            let mut chrome = Chrome::new(&profile);
            chrome.run(&mut sync, &mut b, &profile);
            assert!(
                chrome
                    .sent
                    .iter()
                    .all(|job| matches!(job, Job::Read { .. }))
            );
            assert!(
                !sync.take_moved() && !b.bookmarks_ready.contains(&space),
                "{doc}"
            );
        }
    }
}
