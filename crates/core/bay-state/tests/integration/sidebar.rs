//! What the sidebar lists, and which tabs ⌘1…⌘9 select.

use crate::support;

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use serde_json::json;
use support::browser;

struct Fixture {
    w: String,
    page: String,
    favorite: String,
    root: String,
    child: String,
    empty: String,
    a: String,
    b: String,
    group: String,
    c: String,
    d: String,
    split: String,
}

fn fixture() -> (Browser, Fixture) {
    let mut s = browser();
    s.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = s.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = s.active_tab_id(&w, None).unwrap();
    let add = |s: &mut Browser, name: &str| {
        s.new_tab(
            &w,
            NewTab {
                url: Some(format!("https://{name}.example")),
                background: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let favorite = add(&mut s, "favorite");
    s.pin_tabs(std::slice::from_ref(&favorite), true);
    let leaf = add(&mut s, "leaf");
    let root = s
        .new_pinned_folder(&w, &[], "Root", None, None, None)
        .unwrap();
    let child = s
        .new_pinned_folder(
            &w,
            std::slice::from_ref(&leaf),
            "Child",
            Some(&root),
            None,
            None,
        )
        .unwrap();
    let empty = s
        .new_pinned_folder(&w, &[], "Empty", None, None, Some(&root))
        .unwrap();
    let (a, b) = (add(&mut s, "a"), add(&mut s, "b"));
    let group = s
        .create_group(&[a.clone(), b.clone()], None, None, None)
        .unwrap();
    let (c, d) = (add(&mut s, "c"), add(&mut s, "d"));
    let split = s
        .create_split(&[c.clone(), d.clone()], "horizontal")
        .unwrap();
    s.create_window(CreateWindow {
        url: Some("https://second.example".into()),
        ..Default::default()
    });
    s.activate(&page, Some(&w));
    let f = Fixture {
        w,
        page,
        favorite,
        root,
        child,
        empty,
        a,
        b,
        group,
        c,
        d,
        split,
    };
    (s, f)
}

#[test]
fn the_sidebar_lists_tiles_pinned_folders_and_todays_rows() {
    let (s, f) = fixture();
    let entries = s.sidebar_entries(&f.w, None);
    assert_eq!(entries.tiles, std::slice::from_ref(&f.favorite));
    assert_eq!(
        entries.pinned,
        [format!("f:{}", f.empty), format!("f:{}", f.root)],
        "the empty folder sits before Root"
    );
    // The second window's tab is the space's too: listed last.
    assert_eq!(
        entries.list[..3],
        [
            format!("t:{}", f.page),
            format!("g:{}", f.group),
            format!("s:{}", f.split)
        ]
    );
    assert_eq!(entries.list.len(), 4);
    assert!(entries.pinned_groups.is_empty());
    assert_eq!(s.folder_entries(&f.root), [format!("f:{}", f.child)]);
    assert_eq!(
        s.group_entries(&f.group),
        [format!("t:{}", f.a), format!("t:{}", f.b)]
    );
}

#[test]
fn numbered_tabs_take_a_splits_shown_pane() {
    let (mut s, f) = fixture();
    s.activate(&f.c, Some(&f.w));
    let numbered = s.numbered_tabs(&f.w);
    assert!(
        numbered.contains(&f.c) && !numbered.contains(&f.d),
        "{numbered:?}"
    );
    s.activate(&f.d, Some(&f.w));
    let numbered = s.numbered_tabs(&f.w);
    assert!(
        numbered.contains(&f.d) && !numbered.contains(&f.c),
        "{numbered:?}"
    );
    assert_eq!(numbered[0], f.favorite, "the tiles come first");
}

#[test]
fn folder_layout_index_and_numbered_tabs_match_direct_queries_on_nested_trees() {
    use bay_state::store::{Entry, FolderLayoutIndex};

    let mut s = browser();
    s.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = s.create_window(CreateWindow {
        url: Some("https://start.example".into()),
        ..Default::default()
    });
    let space = s.windows[&w].space_id.clone();

    let add = |s: &mut Browser, url: &str| {
        s.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap()
    };

    // Favorites
    let fav = add(&mut s, "https://fav.example");
    s.pin_tabs(&[fav], true);

    // 5-deep nested folder tree + sibling empty folders with chained before_id anchors
    let r1 = s
        .new_pinned_folder(&w, &[], "R1", None, None, None)
        .unwrap();
    let d2 = s
        .new_pinned_folder(&w, &[], "D2", Some(&r1), None, None)
        .unwrap();
    let d3 = s
        .new_pinned_folder(&w, &[], "D3", Some(&d2), None, None)
        .unwrap();
    let d4 = s
        .new_pinned_folder(&w, &[], "D4", Some(&d3), None, None)
        .unwrap();
    let d5_tab = add(&mut s, "https://d5.example");
    let d5 = s
        .new_pinned_folder(
            &w,
            std::slice::from_ref(&d5_tab),
            "D5",
            Some(&d4),
            None,
            None,
        )
        .unwrap();

    // Direct tabs + split inside d2
    let s1 = add(&mut s, "https://s1.example");
    let s2 = add(&mut s, "https://s2.example");
    let _folder_split = s
        .create_split(&[s1.clone(), s2.clone()], "horizontal")
        .unwrap();
    s.place_tabs(
        &[s1.clone(), s2.clone()],
        bay_state::store::TabPlacement {
            row: Some(true),
            folder_id: Some(d2.clone()),
            ..Default::default()
        },
    );

    // Empty child folders inside d2 with chained before_id anchors
    let empty_b = s
        .new_pinned_folder(&w, &[], "EmptyB", Some(&d2), None, Some(&d3))
        .unwrap();
    let empty_a = s
        .new_pinned_folder(&w, &[], "EmptyA", Some(&d2), None, Some(&empty_b))
        .unwrap();
    let empty_root = s
        .new_pinned_folder(&w, &[], "EmptyRoot", None, None, Some(&r1))
        .unwrap();

    // Pinned group and regular group containing a split
    let pg1 = add(&mut s, "https://pg1.example");
    let pg2 = add(&mut s, "https://pg2.example");
    let pgroup = s
        .create_group(&[pg1.clone(), pg2.clone()], Some("Pinned"), None, None)
        .unwrap();
    s.update_group(
        &pgroup,
        bay_state::store::GroupPatch {
            pinned: Some(true),
            ..Default::default()
        },
    );

    let g1 = add(&mut s, "https://g1.example");
    let g2 = add(&mut s, "https://g2.example");
    let g3 = add(&mut s, "https://g3.example");
    let _group_split = s
        .create_split(&[g1.clone(), g2.clone()], "horizontal")
        .unwrap();
    let rgroup = s
        .create_group(&[g1.clone(), g2.clone(), g3.clone()], None, None, None)
        .unwrap();

    // Activate second pane of the folder split to exercise active split pane selection.
    s.activate(&s2, Some(&w));

    let direct_entries = s.sidebar_entries(&w, None);
    let (indexed_entries, index): (_, FolderLayoutIndex<'_>) = s.sidebar_layout_index(&w, None);
    let standalone_index = s.folder_layout_index(&space);
    assert_eq!(indexed_entries, direct_entries);

    let all_folders = [&r1, &d2, &d3, &d4, &d5, &empty_a, &empty_b, &empty_root];
    for fid in all_folders {
        let expected_entries = s.folder_entries(fid);
        let indexed: Vec<String> = index
            .folder_entries(fid)
            .iter()
            .copied()
            .map(Entry::to_key)
            .collect();
        let standalone: Vec<String> = standalone_index
            .folder_entries(fid)
            .iter()
            .copied()
            .map(Entry::to_key)
            .collect();
        assert_eq!(
            indexed, expected_entries,
            "folder_entries mismatch for {fid}"
        );
        assert_eq!(
            standalone, expected_entries,
            "standalone folder_entries mismatch for {fid}"
        );

        let expected_tabs = s.folder_tab_ids(fid, true);
        let indexed_tabs: Vec<String> = index
            .folder_tab_ids(fid)
            .iter()
            .map(|t| (*t).to_owned())
            .collect();
        let standalone_tabs: Vec<String> = standalone_index
            .folder_tab_ids(fid)
            .iter()
            .map(|t| (*t).to_owned())
            .collect();
        assert_eq!(
            indexed_tabs, expected_tabs,
            "folder_tab_ids mismatch for {fid}"
        );
        assert_eq!(
            standalone_tabs, expected_tabs,
            "standalone folder_tab_ids mismatch for {fid}"
        );

        let expected_empty = expected_entries.is_empty();
        assert_eq!(
            s.folder_is_empty(fid),
            expected_empty,
            "folder_is_empty {fid}"
        );
        assert_eq!(
            index.folder_is_empty(fid),
            expected_empty,
            "index.folder_is_empty {fid}"
        );
    }

    for gid in [&pgroup, &rgroup] {
        let expected = s.group_entries(gid);
        let indexed: Vec<String> = index
            .group_entries(gid)
            .into_iter()
            .map(Entry::to_key)
            .collect();
        assert_eq!(indexed, expected, "group_entries mismatch for {gid}");
    }

    // Legacy recursive numbered_tabs oracle for differential verification.
    fn legacy_row_tab(b: &Browser, entry: &str, active: Option<&str>, out: &mut Vec<String>) {
        match Entry::parse(entry) {
            Some(Entry::Group(id)) => {
                for child in b.group_entries(id) {
                    legacy_row_tab(b, &child, active, out);
                }
            }
            Some(Entry::Folder(id)) => {
                for child in b.folder_entries(id) {
                    legacy_row_tab(b, &child, active, out);
                }
            }
            Some(Entry::Split(id)) => {
                let panes = b
                    .splits
                    .get(id)
                    .map(|v| b.split_row_tabs(v))
                    .unwrap_or_default();
                if let Some(a) = active.filter(|a| panes.iter().any(|p| p == a)) {
                    out.push(a.to_owned());
                    return;
                }
                let last = panes.into_iter().reduce(|a, b_id| {
                    if b.tabs[&b_id].last_active_at.0 > b.tabs[&a].last_active_at.0 {
                        b_id
                    } else {
                        a
                    }
                });
                out.extend(last);
            }
            Some(Entry::Tab(id)) => out.push(id.to_owned()),
            None => {}
        }
    }
    let active = s.active_tab_id(&w, None);
    let mut expected_numbered = direct_entries.tiles.clone();
    for entry in direct_entries.rows() {
        legacy_row_tab(&s, &entry, active.as_deref(), &mut expected_numbered);
    }
    assert_eq!(s.numbered_tabs(&w), expected_numbered);
}
