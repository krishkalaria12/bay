use std::cell::Cell;

use bay_runtime::sidebar::{SidebarLayout, sidebar_layout, sidebar_layout_expanded};
use bay_runtime::sidebar_rows::{Frame, Rows};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, GroupPatch, NewTab, SpacePatch};

struct Fixture {
    b: Browser,
    window: String,
    group: String,
    a: String,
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
        a,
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
        &sidebar_layout_expanded(&f.b, &f.window, None, 216., true, &[], &[]),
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
fn a_fold_without_a_kept_row_clips_the_whole_body_and_reverses_from_its_displayed_height() {
    let mut f = fixture();
    let mut rows = Rows::default();
    let initial = sample(&mut rows, &f, 0., false);
    let full = group(&initial, &f.group).body;
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    let middle = sample(&mut rows, &f, 1.04, false);
    let middle = group(&middle, &f.group);
    assert!(middle.body > 0. && middle.body < full);
    assert_eq!(middle.children[0].height, 36.);
    assert!(middle.body_clip);
    let before = middle.body;
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(false),
            ..Default::default()
        },
    );
    let reversed = sample(&mut rows, &f, 1.04, false);
    assert!((group(&reversed, &f.group).body - before).abs() < 1e-9);
}

#[test]
fn a_kept_active_row_stays_whole_while_its_siblings_fold() {
    let mut f = fixture();
    let mut rows = Rows::default();
    f.b.activate(&f.a, Some(&f.window));
    sample(&mut rows, &f, 0., false);
    f.b.update_group(
        &f.group,
        GroupPatch {
            collapsed: Some(true),
            ..Default::default()
        },
    );
    sample(&mut rows, &f, 1., false);
    let middle = sample(&mut rows, &f, 1.04, false);
    let group = group(&middle, &f.group);
    let kept = group
        .children
        .iter()
        .find(|c| c.key == format!("t:{}", f.a))
        .unwrap();
    assert_eq!(kept.height, 36.);
    assert_eq!(kept.opacity, 1.);
    assert!(!group.body_clip);
    assert!(
        group
            .children
            .iter()
            .filter(|c| c.key != kept.key)
            .all(|c| c.height < 36. && c.opacity < 1.)
    );
    let closed = placed(sample(&mut rows, &f, 1.2, false));
    assert_eq!(
        closed.rows,
        sidebar_layout(&f.b, &f.window, None, 216., true).rows
    );
}

#[test]
fn a_fresh_row_grows_its_gap_and_a_closed_row_keeps_its_saved_label() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    let tab = add(&mut f.b, &f.window);
    let first = sample(&mut rows, &f, 1., false);
    assert_eq!(
        first
            .iter()
            .find(|r| r.key == format!("t:{tab}"))
            .unwrap()
            .height,
        0.
    );
    let middle = sample(&mut rows, &f, 1.09, false);
    let middle = middle.iter().find(|r| r.key == format!("t:{tab}")).unwrap();
    assert!((middle.height - 18.).abs() < 1e-9);
    assert!((middle.opacity - 1. / 3.).abs() < 1e-9);
    sample(&mut rows, &f, 1.3, false);
    f.b.close_tab(&f.page);
    let closing = sample(&mut rows, &f, 2., false);
    let ghost = closing
        .iter()
        .find(|r| r.key == format!("t:{}", f.page))
        .unwrap();
    assert_eq!(ghost.ghost.as_ref().unwrap().0.id, f.page);
    assert!(ghost.ghost.as_ref().unwrap().1);
    assert!(!ghost.interactive);
    assert!(
        !sample(&mut rows, &f, 2.2, false)
            .iter()
            .any(|r| r.key == ghost.key)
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
fn switching_tabs_slides_the_fill_six_points_and_closing_does_not_delay_its_replacement() {
    let mut f = fixture();
    let mut rows = Rows::default();
    sample(&mut rows, &f, 0., false);
    f.b.activate(&f.a, Some(&f.window));
    sample(&mut rows, &f, 1., false);
    let entering = rows
        .highlight(std::slice::from_ref(&f.a), true, 1., false)
        .unwrap();
    assert_eq!(entering.offset, -6.);
    assert_eq!(entering.opacity, 0.);
    let leaving = rows
        .highlight(std::slice::from_ref(&f.page), false, 1.075, false)
        .unwrap();
    assert!(leaving.offset > 0. && leaving.opacity > 0. && leaving.opacity < 1.);
    assert!(
        rows.highlight(&[f.page.clone(), f.a.clone()], true, 1.075, false)
            .is_none()
    );
    assert!(
        rows.highlight(std::slice::from_ref(&f.a), true, 1., true)
            .is_none()
    );
    f.b.close_tab(&f.a);
    sample(&mut rows, &f, 2., false);
    assert!(
        rows.highlight(std::slice::from_ref(&f.page), true, 2., false)
            .is_none()
    );
}
