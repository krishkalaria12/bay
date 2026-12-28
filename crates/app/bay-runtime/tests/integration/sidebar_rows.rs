use std::cell::Cell;

use bay_runtime::sidebar::{SidebarLayout, sidebar_layout, sidebar_layout_files};
use bay_runtime::sidebar_rows::{Frame, Rows};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, GroupPatch, NewTab, SpacePatch};

struct Fixture {
    b: Browser,
    window: String,
    group: String,
    page: String,
}
fn fixture() -> Fixture {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.)),
    );
    let window = b.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = b.active_tab_id(&window, None).unwrap();
    let a = add(&mut b, &window);
    let c = add(&mut b, &window);
    let group = b.create_group(&[a.clone(), c], None, None, None).unwrap();
    b.update_group(
        &group,
        GroupPatch {
            collapsed: Some(false),
            ..Default::default()
        },
    );
    Fixture {
        b,
        window,
        group,
        page,
    }
}
fn add(b: &mut Browser, window: &str) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some("https://new.example".into()),
            background: true,
            ..Default::default()
        },
    )
    .unwrap()
}
fn sample(rows: &mut Rows, f: &Fixture, now: f64, reduced: bool) -> Vec<Frame> {
    rows.sample(
        &f.b,
        &f.window,
        &sidebar_layout_files(&f.b, &f.window, None, 216., true, &[], &[], true),
        now,
        reduced,
    )
}
fn placed(mut frames: Vec<Frame>) -> SidebarLayout {
    let mut rows = Vec::new();
    let mut y = 6.;
    for frame in &mut frames {
        frame.place(y, &mut rows);
        y += frame.height + frame.gap;
    }
    SidebarLayout { rows, height: y }
}
fn group<'a>(frames: &'a [Frame], id: &str) -> &'a Frame {
    frames.iter().find(|f| f.key == format!("g:{id}")).unwrap()
}

#[test]
fn resting_rows_keep_the_source_layout_in_both_fold_states() {
    let mut f = fixture();
    let mut rows = Rows::default();
    let open = placed(sample(&mut rows, &f, 0., false));
    assert_eq!(
        open.rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    let shut = placed(sample(&mut rows, &f, 1.2, false));
    assert_eq!(
        shut.rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn bulk_opening_and_reduced_motion_do_not_animate_rows() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    let opened = (0..4).map(|_| add(&mut f.b, &f.window)).collect::<Vec<_>>();
    let frames = sample(&mut rows, &f, 1., false);
    assert!(
        frames
            .iter()
            .filter(|r| opened.iter().any(|id| r.key == format!("t:{id}")))
            .all(|r| r.height == 36. && r.opacity == 1.)
    );
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    let frames = sample(&mut rows, &f, 2., true);
    assert_eq!(group(&frames, &f.group).body, 0.);
    assert!(!rows.moving(2.));
}

#[test]
fn nested_folders_keep_only_the_active_leaf_when_an_ancestor_closes() {
    let mut f = fixture();
    let mut rows = Rows::default();
    let inner =
        f.b.new_pinned_folder(
            &f.window,
            std::slice::from_ref(&f.page),
            "Inner",
            None,
            None,
            None,
        )
        .unwrap();
    let outer =
        f.b.new_pinned_folder(&f.window, &[], "Outer", None, None, None)
            .unwrap();
    f.b.move_pinned_folder(&inner, None, Some(Some(&outer)));
    f.b.update_pinned_folder(&outer, None, None, Some(false));
    f.b.update_pinned_folder(&inner, None, None, Some(false));
    assert_eq!(
        placed(sample(&mut rows, &f, 0., false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
    f.b.update_pinned_folder(&outer, None, None, Some(true));
    sample(&mut rows, &f, 1., false);
    assert_eq!(
        placed(sample(&mut rows, &f, 1.2, false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn folding_the_space_also_removes_the_empty_pinned_sections_top_gap() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    let space = f.b.windows[&f.window].space_id.clone();
    f.b.update_space(
        &space,
        SpacePatch {
            folded: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    assert_eq!(
        placed(sample(&mut rows, &f, 1.2, false)).rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn completed_closures_release_each_tabs_fold() {
    let mut f = fixture();
    let mut rows = Rows::default();
    for i in 0..500 {
        let tab = add(&mut f.b, &f.window);
        let key = format!("t:{tab}");
        let now = f64::from(i);
        sample(&mut rows, &f, now, false);
        assert!(rows.progress(&key, now).is_some());
        f.b.close_tab(&tab);
        sample(&mut rows, &f, now + 0.3, false);
        sample(&mut rows, &f, now + 0.6, false);
        assert_eq!(rows.progress(&key, now + 0.6), None);
    }
}
