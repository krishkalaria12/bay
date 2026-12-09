//! apps/browser/src/store/sharedCollections.test.mjs: a shared collection added as pinned folders of saved links.
//! (Its payload checks are the share-link codec's, @bay/core sharedCollection.ts, not ported yet.)

use crate::support;

use bay_state::Browser;
use bay_state::store::{CreateWindow, ShareRefused, SharedItem, TabPatch};
use support::browser;

fn link(n: usize) -> SharedItem {
    SharedItem::Link {
        title: format!("Page {n} 日本語"),
        url: format!("https://example.com/page/{n}"),
    }
}

fn folder(title: &str, children: Vec<SharedItem>) -> SharedItem {
    SharedItem::Folder {
        title: title.into(),
        children,
    }
}

fn setup() -> (Browser, String, String, String) {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        url: Some("https://existing.example".into()),
        ..Default::default()
    });
    let space = b.windows[&w].space_id.clone();
    let active = b.windows[&w].active_tab_ids[&space].clone();
    (b, w, space, active)
}

fn import(
    b: &mut Browser,
    w: &str,
    children: Vec<SharedItem>,
    space: Option<&str>,
) -> Result<String, ShareRefused> {
    let window = b.edit_window(Some(w), None);
    b.record_sidebar_edit(window.as_deref(), |b| {
        b.import_shared_collection(w, "Research 📚", &children, space)
    })
}

#[test]
fn a_30_tab_nested_collection_imports_saved_rows_in_order_without_loading_websites() {
    let (mut b, w, space, active) = setup();
    let mut children: Vec<SharedItem> = (0..10).map(link).collect();
    children.push(folder("Nested", (10..30).map(link).collect()));
    let root = import(&mut b, &w, children, None).unwrap();
    assert_eq!(b.pinned_folders[&root].name, "Research 📚");
    let nested = b.child_folder_ids(Some(&root), None)[0].clone();
    assert_eq!(b.pinned_folders[&nested].name, "Nested");
    let ids = b.folder_tab_ids(&root, true);
    assert_eq!(ids.len(), 30);
    let urls: Vec<String> = ids.iter().map(|id| b.tabs[id].url.clone()).collect();
    assert_eq!(
        urls,
        (0..30)
            .map(|n| format!("https://example.com/page/{n}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(b.folder_tab_ids(&nested, true), ids[10..]);
    for id in &ids {
        let t = &b.tabs[id];
        assert!(t.is_row() && t.is_unloaded() && t.navigation.is_none());
        assert_eq!(t.pinned_url.as_ref(), Some(&t.url));
        assert_eq!(t.space_id, space);
    }
    assert_eq!(b.windows[&w].active_tab_ids[&space], active);
    assert_eq!(b.sidebar_undo[&w].len(), 1);
    assert!(b.undo_sidebar_edit(&w).is_some());
    assert!(!b.pinned_folders.contains_key(&root) && !b.pinned_folders.contains_key(&nested));
    assert!(ids.iter().all(|id| !b.tabs.contains_key(id)));
    assert!(b.tabs.contains_key(&active));
}

#[test]
fn empty_nested_folders_retain_anchors_around_direct_rows_and_sibling_folders() {
    let (mut b, w, ..) = setup();
    let children = vec![
        folder("First empty", vec![]),
        link(1),
        folder("Middle empty", vec![]),
        folder("Populated", vec![link(2)]),
        folder("Last empty", vec![]),
    ];
    let root = import(&mut b, &w, children, None).unwrap();
    let folders = b.child_folder_ids(Some(&root), None);
    let (first, middle, populated, last) = (&folders[0], &folders[1], &folders[2], &folders[3]);
    let a = b.folder_tab_ids(&root, false)[0].clone();
    assert_eq!(b.pinned_folders[first].before_id.as_ref(), Some(&a));
    assert_eq!(b.pinned_folders[middle].before_id.as_ref(), Some(populated));
    assert_eq!(b.pinned_folders[populated].before_id.as_ref(), Some(last));
    assert_eq!(b.pinned_folders[last].before_id, None);
}

#[test]
fn undo_removes_the_whole_import_after_an_imported_tab_is_opened_and_reports_its_page() {
    let (mut b, w, space, active) = setup();
    let root = import(&mut b, &w, vec![link(1), link(2)], None).unwrap();
    let ids = b.folder_tab_ids(&root, true);
    b.activate(&ids[0], Some(&w));
    let patch = TabPatch {
        title: Some("Loaded page".into()),
        favicon: Some(Some("loaded icon".into())),
        url: Some("https://example.com/redirect".into()),
        navigation: Some(None),
        ..Default::default()
    };
    b.update_tab(&ids[0], patch, None);
    assert!(b.undo_sidebar_edit(&w).is_some());
    assert!(!b.pinned_folders.contains_key(&root));
    assert!(ids.iter().all(|id| !b.tabs.contains_key(id)));
    assert_eq!(b.windows[&w].active_tab_ids[&space], active);
}

#[test]
fn split_and_selection_snapshots_import_as_independent_folders_and_preserve_their_order() {
    let (mut b, w, ..) = setup();
    for _ in ["split", "selection"] {
        let root = import(&mut b, &w, vec![link(8), link(3)], None).unwrap();
        let titles: Vec<String> = b
            .folder_tab_ids(&root, true)
            .iter()
            .map(|id| b.tabs[id].title.clone())
            .collect();
        assert_eq!(titles, ["Page 8 日本語", "Page 3 日本語"]);
    }
    assert!(b.splits.is_empty());
}

#[test]
fn excessive_nesting_and_private_destinations_leave_the_store_untouched() {
    let (mut b, w, ..) = setup();
    let mut children = vec![link(1)];
    for _ in 0..5 {
        children = vec![folder("Deep", children)];
    }
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let before = b.to_session();
    assert_eq!(
        import(&mut b, &w, children, None),
        Err(ShareRefused::TooDeep)
    );
    assert_eq!(
        import(&mut b, &private, vec![link(1)], None),
        Err(ShareRefused::NoRegularWindow)
    );
    assert_eq!(
        import(&mut b, "missing", vec![link(1)], None),
        Err(ShareRefused::NoRegularWindow)
    );
    assert_eq!(b.to_session(), before);
}

#[test]
fn an_import_targets_the_space_confirmed_before_a_later_window_switch() {
    let (mut b, w, space, _) = setup();
    let other = b.create_space("Other", None, None, None, None);
    b.switch_space(&w, &other);
    let root = import(&mut b, &w, vec![link(1)], Some(&space)).unwrap();
    assert_eq!(b.pinned_folders[&root].space_id, space);
    assert_eq!(b.windows[&w].space_id, other);
}
