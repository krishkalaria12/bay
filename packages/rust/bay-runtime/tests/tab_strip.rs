use std::cell::Cell;

use bay_runtime::tab_strip::{GroupRoom, drop_index, group_width, tab_width, tuck_target};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};

#[test]
fn tab_width_reserves_measured_group_parts_and_rounds_to_half_points() {
    let groups = [GroupRoom {
        chip: 78.,
        expanded: true,
        shown: true,
    }];
    assert_eq!(tab_width(900., 74.5, &groups, 5), 128.5);
}

#[test]
fn a_collapsed_group_keeps_only_its_shown_member_out() {
    assert_eq!(group_width(80., &[100., 200.], false, Some(1)), 291.);
    assert_eq!(group_width(80., &[100., 200.], true, Some(1)), 420.75);
    assert_eq!(group_width(80., &[100., 200.], false, None), 80.);
}

#[test]
fn widths_compact_to_favicon_room_before_overflowing() {
    assert_eq!(tab_width(150., 0., &[], 10), 28.);
    assert_eq!(tab_width(1000., 0., &[], 1), 173.);
}

#[test]
fn reorder_crosses_centres_using_the_dragged_edges() {
    let lefts = [0., 104., 208.];
    let widths = [100., 100., 200.];
    assert_eq!(drop_index(&lefts, &widths, 0, 53.), 0);
    assert_eq!(drop_index(&lefts, &widths, 0, 55.), 1);
    assert_eq!(drop_index(&lefts, &widths, 2, -159.), 0);
}

#[test]
fn tucking_hands_the_window_to_the_last_tab_used_outside_the_group() {
    let mut s = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = s.create_window(CreateWindow {
        url: Some("https://page.example".into()),
        ..Default::default()
    });
    let page = s.active_tab_id(&w, None).unwrap();
    let mut add = |name: &str| {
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
    let (other, a, b) = (add("other"), add("a"), add("b"));
    let group = s
        .create_group(&[a.clone(), b.clone()], None, None, None)
        .unwrap();
    for id in [&other, &page, &a] {
        s.advance(1000.);
        s.activate(id, Some(&w));
    }
    assert_eq!(tuck_target(&s, &w, None, &group), Some(page));
    assert_eq!(tuck_target(&s, &w, None, "missing"), None);
}
