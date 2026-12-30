//! The Bookmarks page's logic (components/pages/BookmarksPage.tsx, bookmarks/FolderTree.tsx, bookmarks/actions.ts).

use std::collections::HashSet;
use std::rc::Rc;

use bay_runtime::bookmarks_page::{
    BookmarksPageCache, Drop, DropOver, FolderStep, apply_drop, bookmark_space_id, dragged,
    drop_for, expanded_for, folder_rows, folder_step, list_ids, path_label, select,
};
use bay_runtime::open::{FolderMode, open_folder};
use bay_state::Browser;
use bay_state::store::CreateWindow;

fn browser() -> (Browser, String, String) {
    let mut b = super::browser();
    let w = b.create_window(CreateWindow::default());
    let space = b.windows[&w].space_id.clone();
    (b, w, space)
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_tree_lists_folders_open_down_to_the_one_shown() {
    let (mut b, _, space) = browser();
    let work = b.add_bookmark_folder(&space, "Work", None, None);
    let deep = b.add_bookmark_folder(&space, "Deep", Some(&work), None);
    b.add_bookmark(&space, "https://a.example/", "A", None, Some(&deep), None);
    let roots = b.bookmarks.roots[&space].clone();
    let closed = folder_rows(
        &b.bookmarks,
        &roots,
        &[roots.bar.clone(), roots.other.clone()].into(),
    );
    let titles: Vec<(&str, usize, bool)> = closed
        .iter()
        .map(|r| (r.title.as_str(), r.depth, r.has_children))
        .collect();
    assert_eq!(
        titles,
        [
            ("Bookmarks Bar", 0, true),
            ("Work", 1, true),
            ("Other Bookmarks", 0, false)
        ]
    );
    let open = expanded_for(&b.bookmarks, &roots, Some(&deep));
    assert!(open.contains(&work));
    let rows = folder_rows(&b.bookmarks, &roots, &open);
    assert_eq!(
        rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["Bookmarks Bar", "Work", "Deep", "Other Bookmarks"]
    );
}

#[test]
fn a_search_lists_every_match_with_its_path() {
    let (mut b, w, space) = browser();
    let work = b.add_bookmark_folder(&space, "Work", None, None);
    let a = b.add_bookmark(
        &space,
        "https://github.com/",
        "GitHub",
        None,
        Some(&work),
        None,
    );
    b.add_bookmark(&space, "https://example.com/", "Example", None, None, None);
    let roots = b.bookmarks.roots[&space].clone();
    assert_eq!(
        list_ids(&b.bookmarks, &roots, Some(&roots.bar), ""),
        [
            work.clone(),
            b.bookmarks.nodes.keys().last().unwrap().clone()
        ]
    );
    assert_eq!(
        list_ids(&b.bookmarks, &roots, Some(&roots.bar), "git"),
        std::slice::from_ref(&a)
    );
    assert_eq!(list_ids(&b.bookmarks, &roots, None, "work"), [work]);
    assert_eq!(path_label(&b.bookmarks, &a), "Bookmarks Bar \u{203a} Work");
    assert_eq!(bookmark_space_id(&b, &w), space);
}

#[test]
fn clicks_pick_rows_as_finder_does() {
    let list = ids(&["a", "b", "c", "d"]);
    let (mut selected, mut anchor) = (Vec::new(), None);
    select(&list, &mut selected, &mut anchor, "b", false, false);
    assert_eq!(selected, ids(&["b"]));
    select(&list, &mut selected, &mut anchor, "d", false, true);
    assert_eq!(selected, ids(&["b", "c", "d"]));
    select(&list, &mut selected, &mut anchor, "a", true, false);
    assert_eq!(selected, ids(&["b", "c", "d", "a"]));
    select(&list, &mut selected, &mut anchor, "c", true, false);
    assert_eq!(selected, ids(&["b", "d", "a"]));
    assert_eq!(
        dragged(&list, &selected, "d"),
        ids(&["a", "b", "d"]),
        "the picked rows, in order"
    );
    assert_eq!(dragged(&list, &selected, "c"), ids(&["c"]));
}

#[test]
fn a_drag_lands_into_a_folders_middle_or_beside_a_row() {
    let row = |id: &str, index, folder, fraction| DropOver::Row {
        id: id.to_owned(),
        index,
        folder,
        fraction,
    };
    let moving = ids(&["x"]);
    assert_eq!(
        drop_for(&row("f", 2, true, 0.5), &moving, Some("bar"), false),
        Some(Drop::Into("f".into()))
    );
    assert_eq!(
        drop_for(&row("f", 2, true, 0.1), &moving, Some("bar"), false),
        Some(Drop::At {
            parent: "bar".into(),
            index: 2
        })
    );
    assert_eq!(
        drop_for(&row("a", 2, false, 0.6), &moving, Some("bar"), false),
        Some(Drop::At {
            parent: "bar".into(),
            index: 3
        })
    );
    assert_eq!(
        drop_for(&row("a", 2, false, 0.6), &moving, Some("bar"), true),
        None,
        "no order in results"
    );
    assert_eq!(
        drop_for(&DropOver::Folder("x".into()), &moving, Some("bar"), false),
        None,
        "not into itself"
    );
}

#[test]
fn rows_dropped_lower_down_keep_their_order() {
    let (mut b, _, space) = browser();
    let list: Vec<String> = ["A", "B", "C", "D"]
        .iter()
        .map(|t| {
            b.add_bookmark(
                &space,
                &format!("https://{t}.example/"),
                t,
                None,
                None,
                None,
            )
        })
        .collect();
    let bar = b.bookmarks.roots[&space].bar.clone();
    let titles = |b: &Browser| -> Vec<String> {
        b.bookmarks
            .folder_children(&bar)
            .iter()
            .map(|n| match n {
                bay_state::store::BookmarkNode::Url { title, .. } => title.clone(),
                _ => String::new(),
            })
            .collect()
    };
    let moving = vec![list[0].clone(), list[1].clone()];
    apply_drop(
        &mut b,
        &Drop::At {
            parent: bar.clone(),
            index: 3,
        },
        &moving,
        &list,
    );
    assert_eq!(titles(&b), ["C", "A", "B", "D"]);
    // Up to the top, and to the end.
    let now: Vec<String> = b.bookmarks.nodes[&bar].children().to_vec();
    apply_drop(
        &mut b,
        &Drop::At {
            parent: bar.clone(),
            index: 0,
        },
        &[now[2].clone(), now[3].clone()],
        &now,
    );
    let now: Vec<String> = b.bookmarks.nodes[&bar].children().to_vec();
    apply_drop(
        &mut b,
        &Drop::At {
            parent: bar.clone(),
            index: 4,
        },
        &[now[0].clone()],
        &now,
    );
    assert_eq!(titles(&b), ["D", "C", "A", "B"]);
}

#[test]
fn open_all_opens_the_folders_links_in_order() {
    let (mut b, w, space) = browser();
    let f = b.add_bookmark_folder(&space, "F", None, None);
    for t in ["a", "b", "c"] {
        b.add_bookmark(
            &space,
            &format!("https://{t}.example/"),
            t,
            None,
            Some(&f),
            None,
        );
    }
    let before: HashSet<String> = b.tabs.keys().cloned().collect();
    open_folder(&mut b, &f, Some(&w), FolderMode::Tabs);
    let key = b.window_list_key(&b.windows[&w]);
    let urls: Vec<String> = b
        .list_ids(&key)
        .iter()
        .filter(|t| !before.contains(*t))
        .map(|t| b.tabs[t].destination().to_owned())
        .collect();
    assert_eq!(
        urls,
        [
            "https://a.example/",
            "https://b.example/",
            "https://c.example/"
        ]
    );
    let windows = b.windows.len();
    open_folder(&mut b, &f, Some(&w), FolderMode::Window);
    assert_eq!(b.windows.len(), windows + 1);
}

#[test]
fn the_arrows_walk_the_tree() {
    // Bar (open) > Work, Travel (closed); Other.
    let rows = [(0, Some(true)), (1, None), (1, Some(false)), (0, None)];
    let from = |key, at| folder_step(key, Some(at), &rows);
    assert_eq!(from("down", 0), Some(FolderStep::Choose(1)));
    assert_eq!(
        from("down", 3),
        Some(FolderStep::Choose(3)),
        "it stops at the end"
    );
    assert_eq!(
        from("right", 0),
        Some(FolderStep::Choose(1)),
        "into an open one"
    );
    assert_eq!(from("right", 2), Some(FolderStep::Toggle(2)));
    assert_eq!(from("right", 1), None);
    assert_eq!(
        from("left", 2),
        Some(FolderStep::Choose(0)),
        "out to its folder"
    );
    assert_eq!(from("left", 0), Some(FolderStep::Toggle(0)));
    assert_eq!(from("left", 3), None);
    assert_eq!(
        folder_step("down", None, &rows),
        Some(FolderStep::Choose(0))
    );
    assert_eq!(folder_step("down", None, &[]), None);
    assert_eq!(from("x", 0), None);
}

#[test]
fn dragged_large_selection_preserves_list_order_and_unselected_single_drag() {
    let list: Vec<String> = (0..50).map(|i| format!("b-{i}")).collect();
    // Pick 30 items (> 8 HashSet threshold) in reverse order.
    let selected: Vec<String> = (0..50)
        .rev()
        .filter(|i| i % 5 != 0 && i % 7 != 0)
        .map(|i| format!("b-{i}"))
        .collect();
    assert!(selected.len() > 8);
    let expected: Vec<String> = (0..50)
        .filter(|i| i % 5 != 0 && i % 7 != 0)
        .map(|i| format!("b-{i}"))
        .collect();

    assert_eq!(
        dragged(&list, &selected, &selected[5]),
        expected,
        "large selection drag must preserve list order"
    );
    assert_eq!(
        dragged(&list, &selected, "b-0"),
        vec!["b-0".to_owned()],
        "dragging an unselected row drags only that row"
    );
}

#[test]
fn list_ids_multi_word_case_insensitive_search_matches_titles_urls_and_folders() {
    let (mut b, _, space) = browser();
    let rust_folder = b.add_bookmark_folder(&space, "Rust Docs", None, None);
    let match_both = b.add_bookmark(
        &space,
        "https://doc.rust-lang.org/std/",
        "Standard Library Reference",
        None,
        Some(&rust_folder),
        None,
    );
    let _other = b.add_bookmark(
        &space,
        "https://example.com/news",
        "Daily News",
        None,
        None,
        None,
    );
    let roots = b.bookmarks.roots[&space].clone();

    assert_eq!(
        list_ids(&b.bookmarks, &roots, Some(&roots.bar), "  RUST   std "),
        vec![match_both.clone()]
    );
    assert_eq!(
        list_ids(&b.bookmarks, &roots, Some(&roots.bar), "rust docs"),
        vec![rust_folder.clone()]
    );
    assert!(list_ids(&b.bookmarks, &roots, Some(&roots.bar), "nonexistent term").is_empty());
    assert_eq!(
        list_ids(&b.bookmarks, &roots, Some(&roots.bar), "   "),
        b.bookmarks.nodes[&roots.bar].children()
    );
}

#[test]
fn apply_drop_large_selection_preserves_relative_order() {
    let (mut b, _, space) = browser();
    let list: Vec<String> = (0..30)
        .map(|i| {
            b.add_bookmark(
                &space,
                &format!("https://item{i}.example/"),
                &format!("Item {i}"),
                None,
                None,
                None,
            )
        })
        .collect();
    let bar = b.bookmarks.roots[&space].bar.clone();
    // Move 12 non-contiguous items (> 8 HashSet threshold) to index 25.
    let moving: Vec<String> = (0..12).map(|i| list[i * 2].clone()).collect();
    apply_drop(
        &mut b,
        &Drop::At {
            parent: bar.clone(),
            index: 25,
        },
        &moving,
        &list,
    );
    let after: Vec<String> = b.bookmarks.nodes[&bar].children().to_vec();
    let mut expected: Vec<String> = (0..25)
        .filter(|i| !(i % 2 == 0 && *i < 24))
        .map(|i| list[i].clone())
        .collect();
    expected.extend(moving);
    expected.extend((25..30).map(|i| list[i].clone()));
    assert_eq!(after, expected);
}

#[test]
fn apply_drop_backward_across_folders_and_cycle_rejection() {
    let (mut b, _, space) = browser();
    let list: Vec<String> = (0..20)
        .map(|i| {
            b.add_bookmark(
                &space,
                &format!("https://n{i}.example/"),
                &format!("N{i}"),
                None,
                None,
                None,
            )
        })
        .collect();
    let parent_f = b.add_bookmark_folder(&space, "Parent", None, None);
    let child_f = b.add_bookmark_folder(&space, "Child", Some(&parent_f), None);
    let roots = b.bookmarks.roots[&space].clone();

    // Drag 10 items from the bottom backward to index 2.
    let all_bar = b.bookmarks.nodes[&roots.bar].children().to_vec();
    let moving: Vec<String> = list[10..20].to_vec();
    apply_drop(
        &mut b,
        &Drop::At {
            parent: roots.bar.clone(),
            index: 2,
        },
        &moving,
        &all_bar,
    );
    let after = b.bookmarks.nodes[&roots.bar].children();
    assert_eq!(&after[0..2], &list[0..2]);
    assert_eq!(&after[2..12], &list[10..20]);
    assert_eq!(&after[12..20], &list[2..10]);
    assert_eq!(after[20], parent_f);

    // Drag `parent_f` + 2 links into `child_f`: `parent_f` must be rejected (cycle), links move.
    apply_drop(
        &mut b,
        &Drop::Into(child_f.clone()),
        &[parent_f.clone(), list[0].clone(), list[1].clone()],
        &all_bar,
    );
    assert_eq!(
        b.bookmarks.nodes[&child_f].children(),
        &[list[0].clone(), list[1].clone()]
    );
    assert_eq!(
        b.bookmarks.nodes[&parent_f].parent_id(),
        Some(roots.bar.as_str()),
        "folder must never move into its own descendant"
    );

    // Drag 10 items across into Other Bookmarks.
    apply_drop(&mut b, &Drop::Into(roots.other.clone()), &moving, &all_bar);
    assert_eq!(
        b.bookmarks.nodes[&roots.other].children(),
        moving.as_slice()
    );
}

#[test]
fn bookmarks_page_cache_hits_on_unchanged_rev_and_invalidates_precisely() {
    let (mut b, w, space) = browser();
    let work = b.add_bookmark_folder(&space, "Work", None, None);
    let sub = b.add_bookmark_folder(&space, "Sub", Some(&work), None);
    let a = b.add_bookmark(&space, "https://a.example/", "Alpha", None, None, None);
    let c = b.add_bookmark(
        &space,
        "https://c.example/",
        "Charlie",
        None,
        Some(&work),
        None,
    );
    let roots = b.bookmarks.roots[&space].clone();
    let mut expanded = expanded_for(&b.bookmarks, &roots, Some(&roots.bar));
    let mut expanded_rev = 1u64;
    let mut cache = BookmarksPageCache::default();

    // First call populates both caches.
    let (ids1, list_changed1) = cache.list_ids(&b.bookmarks, &roots, Some(&roots.bar), "");
    let (tree1, tree_ids1, tree_changed1) =
        cache.folder_rows(&b.bookmarks, &roots, &expanded, expanded_rev);
    assert!(list_changed1);
    assert!(tree_changed1);
    assert_eq!(*ids1, vec![work.clone(), a.clone()]);
    assert_eq!(
        tree1
            .iter()
            .map(|r| (r.title.as_str(), r.depth, r.has_children))
            .collect::<Vec<_>>(),
        vec![
            ("Bookmarks Bar", 0, true),
            ("Work", 1, true),
            ("Other Bookmarks", 0, false),
        ]
    );
    assert_eq!(
        *tree_ids1,
        vec![roots.bar.clone(), work.clone(), roots.other.clone()]
    );

    // Unrelated browser mutation (new tab) does NOT bump bookmarks.rev(): O(1) cache hit!
    b.new_tab(
        &w,
        bay_state::store::NewTab {
            url: Some("https://unrelated.example/".into()),
            background: true,
            ..Default::default()
        },
    );
    let (ids2, list_changed2) = cache.list_ids(&b.bookmarks, &roots, Some(&roots.bar), "");
    let (tree2, tree_ids2, tree_changed2) =
        cache.folder_rows(&b.bookmarks, &roots, &expanded, expanded_rev);
    assert!(!list_changed2);
    assert!(!tree_changed2);
    assert!(Rc::ptr_eq(&ids1, &ids2));
    assert!(Rc::ptr_eq(&tree1, &tree2));
    assert!(Rc::ptr_eq(&tree_ids1, &tree_ids2));

    // Toggling expanded folder invalidates tree cache ONLY; list_ids stays cached.
    expanded.insert(work.clone());
    expanded_rev += 1;
    let (ids3, list_changed3) = cache.list_ids(&b.bookmarks, &roots, Some(&roots.bar), "");
    let (tree3, _, tree_changed3) =
        cache.folder_rows(&b.bookmarks, &roots, &expanded, expanded_rev);
    assert!(!list_changed3);
    assert!(Rc::ptr_eq(&ids1, &ids3));
    assert!(tree_changed3);
    assert_eq!(
        tree3.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        vec![
            roots.bar.as_str(),
            work.as_str(),
            sub.as_str(),
            roots.other.as_str()
        ]
    );

    // Changing folder or query invalidates list_ids ONLY; tree stays cached.
    let (ids4, list_changed4) = cache.list_ids(&b.bookmarks, &roots, Some(&work), "");
    let (tree4, _, tree_changed4) =
        cache.folder_rows(&b.bookmarks, &roots, &expanded, expanded_rev);
    assert!(list_changed4);
    assert_eq!(*ids4, vec![sub.clone(), c.clone()]);
    assert!(!tree_changed4);
    assert!(Rc::ptr_eq(&tree3, &tree4));

    let (ids5, list_changed5) = cache.list_ids(&b.bookmarks, &roots, Some(&work), "charlie");
    assert!(list_changed5);
    assert_eq!(*ids5, vec![c.clone()]);

    // Bookmark mutation bumps bookmarks.rev() -> invalidates BOTH list and tree caches.
    let d = b.add_bookmark(
        &space,
        "https://d.example/",
        "Delta",
        None,
        Some(&work),
        None,
    );
    let (ids6, list_changed6) = cache.list_ids(&b.bookmarks, &roots, Some(&work), "");
    let (tree6, _, tree_changed6) =
        cache.folder_rows(&b.bookmarks, &roots, &expanded, expanded_rev);
    assert!(list_changed6);
    assert!(tree_changed6);
    assert_eq!(*ids6, vec![sub, c, d]);
    assert_eq!(tree6.len(), 4);
}
