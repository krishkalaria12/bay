//! The Bookmarks page's logic (components/pages/BookmarksPage.tsx, bookmarks/FolderTree.tsx, bookmarks/actions.ts).

use std::cell::Cell;
use std::collections::HashSet;

use bay_runtime::bookmarks_page::{
    Drop, DropOver, FolderStep, apply_drop, bookmark_space_id, dragged, drop_for, expanded_for,
    folder_rows, folder_step, list_ids, path_label, select,
};
use bay_runtime::open::{FolderMode, open_folder};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow};

fn browser() -> (Browser, String, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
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
    let titles: Vec<String> = b
        .bookmarks
        .folder_children(&bar)
        .iter()
        .map(|n| match n {
            bay_state::store::BookmarkNode::Url { title, .. } => title.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(titles, ["C", "A", "B", "D"]);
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
    let titles: Vec<String> = b
        .bookmarks
        .folder_children(&bar)
        .iter()
        .map(|n| match n {
            bay_state::store::BookmarkNode::Url { title, .. } => title.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(titles, ["D", "C", "A", "B"]);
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
