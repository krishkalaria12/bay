//! The sidebar's rows and drops (components/sidebar/Sidebar.tsx, dnd.tsx) on a window with Essentials, a folder, a
//! group and a split.

use std::cell::Cell;

use bay_runtime::sidebar::{
    DragSource, Drop, RowKind, apply_drop, drop_at, sidebar_layout, sidebar_layout_with,
    tile_columns,
};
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
    assert_eq!(a.indent, 12.);
    assert_eq!(a.parent.as_deref(), Some(f.group.as_str()));
}

#[test]
fn the_line_sits_in_its_own_padding_with_no_row_gaps_beside_it() {
    let (s, f) = fixture();
    let layout = sidebar_layout(&s, &f.w, None, INNER, true);
    let at = layout.rows.iter().position(|r| r.key == "divider").unwrap();
    let (before, line, after) = (&layout.rows[at - 1], &layout.rows[at], &layout.rows[at + 1]);
    assert_eq!(line.y, before.y + before.height);
    assert_eq!(after.y, line.y + line.height);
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
fn tiles_fill_the_width_until_they_wrap() {
    assert_eq!(tile_columns(1, INNER), (1, 216.));
    assert_eq!(tile_columns(2, INNER).0, 2);
    assert_eq!(tile_columns(9, INNER).0, 3);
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
    let live = sidebar_layout_with(&s, &f.w, None, INNER, false, &[("lf-1".to_owned(), 80.)]);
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
fn compact_density_shrinks_rows_and_tiles_but_keeps_their_gaps() {
    let (mut s, f) = fixture();
    let roomy = sidebar_layout(&s, &f.w, None, INNER, true);
    s.update_settings([("density".to_owned(), json!("compact"))]);
    let compact = sidebar_layout(&s, &f.w, None, INNER, true);
    let page = format!("t:{}", f.page);
    assert_eq!(compact.row(&page).unwrap().height, 30.);
    assert_eq!(compact.row("tiles").unwrap().height, 35.);
    assert_eq!(
        compact.row("divider").unwrap().height,
        roomy.row("divider").unwrap().height
    );
    for (a, b) in compact.rows.windows(2).zip(roomy.rows.windows(2)) {
        assert_eq!(
            a[1].y - a[0].y - a[0].height,
            b[1].y - b[0].y - b[0].height,
            "{}",
            a[1].key
        );
    }
    assert!(compact.height < roomy.height);
}

#[test]
fn an_empty_pinned_section_keeps_its_drop_zone_above_the_line() {
    let mut s = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = s.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let layout = sidebar_layout(&s, &w, None, INNER, true);
    let title = layout.row("space-title").unwrap();
    let line = layout.row("divider").unwrap();
    assert_eq!(line.y, title.y + title.height + 12.);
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
