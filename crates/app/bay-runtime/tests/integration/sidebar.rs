//! The sidebar's rows and drops (components/sidebar/Sidebar.tsx, dnd.tsx) on a window with Essentials, a folder, a
//! group and a split.

use std::cell::Cell;

use bay_runtime::sidebar::{
    DragSource, Drop, FOLDER_INDENT, ROW_GAP, RowKind, TabMarks, apply_drop, drop_at,
    sidebar_layout, sidebar_layout_files,
};
use bay_runtime::unread::Unread;
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};
use serde_json::json;

const INNER: f64 = 216.;

struct Fixture {
    w: String,
    page: String,
    favorite: String,
    folder: String,
    a: String,
    b: String,
    group: String,
    c: String,
}

fn fixture() -> (Browser, Fixture) {
    let mut s = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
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
    let folder = s
        .new_pinned_folder(&w, std::slice::from_ref(&leaf), "Docs", None, None, None)
        .unwrap();
    let (a, b) = (add(&mut s, "a"), add(&mut s, "b"));
    let group = s
        .create_group(&[a.clone(), b.clone()], None, None, None)
        .unwrap();
    let c = add(&mut s, "c");
    let f = Fixture {
        w,
        page,
        favorite,
        folder,
        a,
        b,
        group,
        c,
    };
    (s, f)
}

fn keys(s: &Browser, f: &Fixture) -> Vec<String> {
    sidebar_layout(s, &f.w, None, INNER, true)
        .rows
        .iter()
        .map(|r| r.key.clone())
        .collect()
}

#[test]
fn rows_run_tiles_title_pinned_line_then_the_list_and_new_tab() {
    let (s, f) = fixture();
    let k = keys(&s, &f);
    let at = |key: &str| {
        k.iter()
            .position(|x| x == key)
            .unwrap_or_else(|| panic!("{key} in {k:?}"))
    };
    assert!(at("tiles") < at("space-title"));
    assert!(at("space-title") < at(&format!("f:{}", f.folder)));
    assert!(at(&format!("f:{}", f.folder)) < at("divider"));
    assert!(at("divider") < at(&format!("t:{}", f.page)));
    assert!(
        at(&format!("g:{}", f.group)) < at(&format!("t:{}", f.a)),
        "a group's members follow it"
    );
    assert_eq!(
        k.last().map(String::as_str),
        Some("new-tab"),
        "new tabs go at the bottom here"
    );
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let a = layout.row(&format!("t:{}", f.a)).unwrap();
    assert_eq!(a.indent, FOLDER_INDENT);
    assert_eq!(a.parent.as_deref(), Some(f.group.as_str()));
}

#[test]
fn rows_are_one_gap_apart_but_for_the_line_which_parts_only_what_is_pinned() {
    let (s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let title = layout
        .rows
        .iter()
        .position(|r| r.key == "space-title")
        .unwrap();
    for pair in layout.rows[title..].windows(2) {
        let gap = pair[1].y - pair[0].y - pair[0].height;
        let line = pair.iter().any(|r| r.key == "divider");
        assert_eq!(gap, if line { 0. } else { ROW_GAP }, "{}", pair[1].key);
    }
    let line = |s: &Browser, w: &str| {
        let layout = sidebar_layout(s, w, None, INNER, true);
        layout.row("divider").unwrap().kind.clone()
    };
    assert_eq!(line(&s, &f.w), RowKind::Divider { parts: true });
    let mut bare = Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
    let w = bare.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    assert_eq!(line(&bare, &w), RowKind::Divider { parts: false });
}

#[test]
fn rows_never_overlap() {
    let (s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    for pair in layout.rows.windows(2) {
        assert!(
            pair[1].y >= pair[0].y + pair[0].height,
            "{} overlaps {}",
            pair[1].key,
            pair[0].key
        );
    }
}

#[test]
fn a_tab_dropped_above_another_moves_before_it() {
    let (mut s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let page = layout.row(&format!("t:{}", f.page)).unwrap().clone();
    let source = DragSource::Tabs {
        ids: vec![f.c.clone()],
        tile: false,
        split: false,
    };
    let target = drop_at(&layout, &s, &source, 50., page.y + 2., INNER, false);
    let Drop::Tabs(placement) = &target.drop else {
        panic!("{target:?}")
    };
    assert_eq!(placement.before_id.as_deref(), Some(f.page.as_str()));
    assert_eq!(placement.row, Some(false));
    apply_drop(&mut s, &f.w, &source, &target.drop);
    let list = s.sidebar_entries(&f.w, None).list;
    assert_eq!(list[0], format!("t:{}", f.c));
    assert!(s.undo_sidebar_edit(&f.w).is_some(), "Undo takes it back");
    assert_eq!(
        s.sidebar_entries(&f.w, None).list[0],
        format!("t:{}", f.page)
    );
}

#[test]
fn above_the_line_a_tab_is_pinned_and_on_a_folder_it_goes_in() {
    let (s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let source = DragSource::Tabs {
        ids: vec![f.c.clone()],
        tile: false,
        split: false,
    };
    let divider = layout.row("divider").unwrap();
    let target = drop_at(&layout, &s, &source, 50., divider.y + 1., INNER, false);
    assert!(
        matches!(&target.drop, Drop::Tabs(p) if p.row == Some(true)),
        "{target:?}"
    );
    let folder = layout.row(&format!("f:{}", f.folder)).unwrap();
    let target = drop_at(&layout, &s, &source, 50., folder.mid(), INNER, false);
    assert!(
        matches!(&target.drop, Drop::Tabs(p) if p.folder_id.as_deref() == Some(f.folder.as_str())),
        "{target:?}"
    );
    assert_eq!(target.into.as_deref(), Some(f.folder.as_str()));
}

#[test]
fn over_the_tiles_it_becomes_an_essential_and_held_on_a_tab_it_groups() {
    let (mut s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let source = DragSource::Tabs {
        ids: vec![f.c.clone()],
        tile: false,
        split: false,
    };
    let tiles = layout.row("tiles").unwrap();
    let target = drop_at(&layout, &s, &source, 10., tiles.mid(), INNER, false);
    assert!(
        matches!(&target.drop, Drop::Tabs(p) if p.pinned && p.before_id.as_deref() == Some(f.favorite.as_str())),
        "{target:?}"
    );
    let page = layout.row(&format!("t:{}", f.page)).unwrap();
    let target = drop_at(&layout, &s, &source, 50., page.mid(), INNER, true);
    assert_eq!(target.drop, Drop::Merge(f.page.clone()));
    apply_drop(&mut s, &f.w, &source, &target.drop);
    assert!(
        s.groups
            .values()
            .any(|g| g.tab_ids.contains(&f.page) && g.tab_ids.contains(&f.c))
    );
}

#[test]
fn a_collapsed_group_hides_its_members_but_the_shown_tab() {
    let (mut s, f) = fixture();
    s.update_group(
        &f.group,
        bay_state::store::GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    assert!(!keys(&s, &f).contains(&format!("t:{}", f.b)));
    s.activate(&f.b, Some(&f.w));
    let k = keys(&s, &f);
    assert!(
        k.contains(&format!("t:{}", f.b)) && !k.contains(&format!("t:{}", f.a)),
        "{k:?}"
    );
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    assert!(matches!(
        layout.row(&format!("g:{}", f.group)).unwrap().kind,
        RowKind::Group {
            collapsed: true,
            ..
        }
    ));
}

#[test]
fn live_folders_sit_between_the_pinned_groups_and_the_list() {
    let (s, f) = fixture();
    let plain = sidebar_layout(&s, &f.w, None, INNER, false);
    let live = sidebar_layout_files(
        &s,
        &f.w,
        None,
        INNER,
        false,
        &[("lf-1".to_owned(), 80.)],
        &[],
        false,
    );
    let row = live.row("l:lf-1").expect("the live folder's block");
    assert_eq!(row.kind, RowKind::Live("lf-1".into()));
    assert_eq!(row.height, 80.);
    let divider = live.row("divider").unwrap();
    assert!(row.y > divider.y);
    let first_listed = |l: &bay_runtime::sidebar::SidebarLayout| {
        l.rows
            .iter()
            .find(|r| r.key == format!("g:{}", f.group))
            .map(|r| r.y)
            .unwrap()
    };
    assert_eq!(first_listed(&live) - first_listed(&plain), 80. + 7.);
    assert!(plain.row("l:lf-1").is_none());
}

#[test]
fn wrapped_favorites_anchor_cards_to_their_own_grid_row() {
    let (mut b, f) = fixture();
    for index in 0..8 {
        let tab = b
            .new_tab(
                &f.w,
                NewTab {
                    url: Some(format!("https://favorite{index}.example/")),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        b.pin_tabs(&[tab], true);
    }
    let layout = sidebar_layout(&b, &f.w, None, INNER, true);
    let row = layout.row_of_tab(&f.favorite).unwrap();
    let RowKind::Tiles { ids, columns, .. } = &row.kind else {
        panic!("expected favorite grid")
    };
    for (index, id) in ids.iter().enumerate() {
        assert_eq!(
            layout.tab_top(id),
            Some(
                row.y
                    + (index / columns) as f64
                        * (bay_runtime::sidebar::PINNED_HEIGHT + bay_runtime::sidebar::TILE_GAP)
            )
        );
    }
}

#[test]
fn hiding_the_only_space_header_keeps_its_folded_pins_accessible() {
    let (mut s, f) = fixture();
    let space = s.windows[&f.w].space_id.clone();
    s.spaces.get_mut(&space).unwrap().folded = Some(true);
    s.update_settings([("hideSingleSpaceHeader".into(), json!(true))]);
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    assert!(
        !layout
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::SpaceTitle))
    );
    assert!(layout.rows.iter().any(|r| r.tab_ids.contains(&f.favorite)));
    assert!(
        layout
            .rows
            .iter()
            .any(|r| matches!(r.kind, RowKind::Folder { .. }))
    );
}

#[test]
fn split_keys_select_by_id_and_close_only_the_chosen_document() {
    use bay_runtime::sidebar::{close_split_target, pane_name, split_target};
    let (mut b, f) = fixture();
    let tabs = [f.page.clone(), f.c.clone()];
    for (i, id) in tabs.iter().enumerate() {
        b.tabs[id].title = format!("{} revision {i}", "Long document title ".repeat(8));
        b.tabs[id].url = format!("https://docs.example/{i}");
    }
    let split = b.create_split(&tabs, "horizontal").unwrap();
    b.activate(&f.page, Some(&f.w));
    assert!(pane_name(&b, &b.tabs[&f.c]).ends_with("revision 1 — docs.example"));
    b.tabs[&f.c].title = b.tabs[&f.page].title.clone();
    assert!(pane_name(&b, &b.tabs[&f.c]).ends_with("docs.example/1"));
    assert!(pane_name(&b, &b.tabs[&f.page]).ends_with("docs.example/0"));
    let target = split_target(&b, &f.w, &split, None, 1).unwrap();
    assert_eq!(target, f.c);
    assert_eq!(b.active_tab_id_ref(&f.w, None), Some(f.page.as_str()));
    b.flip_split(&split);
    assert_eq!(
        split_target(&b, &f.w, &split, Some(&target), 0),
        Some(f.c.clone())
    );
    assert_eq!(
        close_split_target(&mut b, &f.w, &split, &target),
        Some(f.page.clone())
    );
    assert!(!b.tabs.contains_key(&f.c));
    assert!(b.tabs.contains_key(&f.page));
    assert_eq!(b.active_tab_id_ref(&f.w, None), Some(f.page.as_str()));
    assert!(close_split_target(&mut b, &f.w, &split, &f.page).is_none());
}

#[test]
fn closing_a_pinned_pane_leaves_its_sibling_loaded_and_background_splits_inactive() {
    for background in [false, true] {
        let (mut b, f) = fixture();
        let tabs = [f.page.clone(), f.c.clone()];
        let split = b.create_split(&tabs, "horizontal").unwrap();
        b.pin_rows(&tabs, true);
        assert!(b.is_pinned_split(&b.splits[&split]));
        b.activate(&f.page, Some(&f.w));
        if background {
            b.activate(&f.a, Some(&f.w));
        }
        bay_runtime::sidebar::close_tab_target(&mut b, &f.w, &f.page);
        assert!(b.split_of(&f.c).is_none());
        assert!(b.tabs[&f.c].is_loaded());
        assert!(!b.tabs[&f.page].is_loaded());
        let active = if background { &f.a } else { &f.c };
        assert_eq!(b.active_tab_id_ref(&f.w, None), Some(active.as_str()));
    }
}

#[test]
fn a_tab_is_called_what_its_row_shows() {
    let name = || "Inbox".to_owned();
    assert_eq!(TabMarks::default().spoken(name(), None), "Inbox");
    let marks = TabMarks {
        unread: Some(&Unread::Dot),
        muted: true,
        playing: true,
        loading: true,
        asleep: false,
    };
    assert_eq!(
        marks.spoken(name(), Some("mail.example/b".to_owned())),
        "Inbox, mail.example/b, unread, muted, loading"
    );
    let marks = TabMarks {
        playing: true,
        asleep: true,
        ..TabMarks::default()
    };
    assert_eq!(marks.spoken(name(), None), "Inbox, playing audio, asleep");
}

#[test]
fn compact_tiles_accept_drops_at_the_second_row() {
    let (mut b, f) = fixture();
    b.update_settings([("density".into(), serde_json::json!("compact"))]);
    for _ in 0..8 {
        let tab = b.new_tab(&f.w, NewTab::default()).unwrap();
        b.pin_tabs(&[tab], true);
    }
    let layout = sidebar_layout(&b, &f.w, None, INNER, true);
    let row = layout.row("tiles").unwrap();
    let RowKind::Tiles { ids, columns, .. } = &row.kind else {
        panic!()
    };
    let source = DragSource::Tabs {
        ids: vec![f.c],
        tile: false,
        split: false,
    };
    let target = drop_at(&layout, &b, &source, 0., row.y + 43., INNER, false);
    assert!(matches!(target.drop,Drop::Tabs(p) if p.before_id.as_ref()==ids.get(*columns)));
}

#[test]
fn folder_row_empty_flag_and_collapsed_active_tab_match_store() {
    let (mut b, f) = fixture();
    let empty_folder = b
        .new_pinned_folder(&f.w, &[], "Empty", None, None, None)
        .unwrap();
    let parent_of_empty = b
        .new_pinned_folder(&f.w, &[], "ParentOfEmpty", None, None, None)
        .unwrap();
    let _nested_empty = b
        .new_pinned_folder(&f.w, &[], "NestedEmpty", Some(&parent_of_empty), None, None)
        .unwrap();

    // Collapse the populated folder and activate its tab so collapsed active reveal is covered.
    let member = b.folder_tab_ids(&f.folder, true)[0].clone();
    b.update_pinned_folder(&f.folder, None, None, Some(true));
    b.activate(&member, Some(&f.w));

    let layout = sidebar_layout(&b, &f.w, None, INNER, true);
    for row in &layout.rows {
        if let RowKind::Folder { id, empty, .. } = &row.kind {
            assert_eq!(
                *empty,
                b.folder_entries(id).is_empty(),
                "RowKind::Folder.empty mismatch for {id}"
            );
            assert_eq!(
                row.tab_ids,
                b.folder_tab_ids(id, true),
                "Row.tab_ids mismatch for {id}"
            );
        }
    }
    assert!(matches!(
        layout.row(&format!("f:{empty_folder}")).unwrap().kind,
        RowKind::Folder { empty: true, .. }
    ));
    assert!(matches!(
        layout.row(&format!("f:{parent_of_empty}")).unwrap().kind,
        RowKind::Folder { empty: false, .. }
    ));
    assert!(
        layout.row(&format!("t:{member}")).is_some(),
        "collapsed folder keeps active tab visible"
    );
}

#[test]
fn live_sidebar_block_layouts_match_single_folder_layout() {
    use std::collections::HashSet;

    use bay_live::{Filters, FolderKind, LiveFolder, LiveItem, LiveState};
    use bay_runtime::sidebar::{live_block_layout, live_sidebar_block_layouts};
    use bay_state::model::LiveItem as TabLiveItem;

    let (mut b, f) = fixture();
    let space = b.windows[&f.w].space_id.clone();
    let mut state = LiveState::default();
    let mut completed_open = HashSet::new();

    for i in 0..5 {
        let fid = format!("lf-{i}");
        state.folder_order.push(fid.clone());
        state.folders.insert(
            fid.clone(),
            LiveFolder {
                id: fid.clone(),
                space_id: space.clone(),
                kind: FolderKind::Feed,
                name: format!("Feed {i}"),
                icon: None,
                collapsed: i == 2,
                sources: vec![],
                filters: Filters::ALL,
                created_at: 0,
                extra: Default::default(),
            },
        );
        state.items.insert(
            fid.clone(),
            vec![LiveItem {
                id: format!("item-{i}"),
                source: "rss".into(),
                url: format!("https://feed{i}.example/1"),
                title: format!("Item {i}"),
                subtitle: String::new(),
                icon: None,
                updated_at: 1_764_000_000_000,
                section: None,
                pr: None,
                doc: None,
            }],
        );
        if i % 2 == 0 {
            completed_open.insert(fid);
        }
    }

    // Add both matching and stray live tabs across folders, and activate a stray tab.
    let active_tab = b
        .new_tab(
            &f.w,
            NewTab {
                url: Some("https://stray.example".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    b.tabs.get_mut(&active_tab).unwrap().live_item = Some(TabLiveItem {
        folder_id: "lf-1".into(),
        item_id: "removed-item".into(),
        extra: Default::default(),
    });
    let matching_tab = b
        .new_tab(
            &f.w,
            NewTab {
                url: Some("https://feed0.example/1".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    b.tabs.get_mut(&matching_tab).unwrap().live_item = Some(TabLiveItem {
        folder_id: "lf-0".into(),
        item_id: "item-0".into(),
        extra: Default::default(),
    });
    b.activate(&active_tab, Some(&f.w));

    let now_ms = 1_764_000_000_000;
    let batched = live_sidebar_block_layouts(&b, &state, &f.w, None, &completed_open, now_ms);
    assert_eq!(batched.len(), 5);
    for (fid, layout) in &batched {
        let single = live_block_layout(
            &b,
            &state,
            &f.w,
            None,
            fid,
            completed_open.contains(fid),
            now_ms,
        );
        assert_eq!(*layout, single, "mismatch for {fid}");
    }

    // Private window returns no live blocks.
    let priv_w = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://private.example".into()),
        ..Default::default()
    });
    assert!(
        live_sidebar_block_layouts(&b, &state, &priv_w, None, &completed_open, now_ms).is_empty()
    );
}
