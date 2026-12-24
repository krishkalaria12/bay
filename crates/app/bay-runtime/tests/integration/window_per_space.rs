//! One window per space, beyond the store: links from other apps, programs that switch spaces, and page swipes.

use std::cell::Cell;

use bay_runtime::control::ops::dispatch_store_method;
use bay_runtime::mac_integration::{self as mac, Command};
use bay_runtime::{WindowOp, Windows, little_bay};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, LinkDestination};
use serde_json::{Value, json};

fn set(b: &mut Browser, key: &str, value: Value) {
    b.update_settings([(key.to_owned(), value)]);
}

fn window(b: &mut Browser, space: &str, url: &str) -> String {
    b.create_window(CreateWindow {
        url: Some(url.into()),
        space_id: Some(space.into()),
        ..Default::default()
    })
}

/// A window on each of two spaces, the second's in front: the windows, then the spaces.
fn two(on: bool) -> (Browser, [String; 2], [String; 2]) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let home = b.space_order[0].clone();
    let work = b.create_space("Work", None, None, None, None);
    set(&mut b, "oneWindowPerSpace", json!(on));
    let one = window(&mut b, &home, "https://a.com");
    let other = window(&mut b, &work, "https://b.com");
    (b, [one, other], [home, work])
}

#[test]
fn a_link_with_no_rule_opens_in_the_window_last_in_front() {
    let (mut b, [home, work], _) = two(true);
    let front = little_bay::open_external(&mut b, &["https://c.com/".into()], None);
    assert_eq!(front.as_deref(), Some(work.as_str()));
    b.set_focused_window(&home);
    let front = little_bay::open_external(&mut b, &["https://d.com/".into()], None);
    assert_eq!(front.as_deref(), Some(home.as_str()));
    assert_eq!(b.windows.len(), 2);
}

#[test]
fn a_chosen_place_for_links_still_wins() {
    let (mut b, ..) = two(true);
    set(&mut b, "externalLinkDefault", json!({"kind": "littleBay"}));
    assert_eq!(
        little_bay::default_destination(&b),
        LinkDestination::LittleBay
    );
    let (b, ..) = two(false);
    assert_eq!(
        little_bay::default_destination(&b),
        LinkDestination::LittleBay,
        "as before with the setting off"
    );
}

#[test]
fn a_program_switching_spaces_hears_of_the_window_that_shows_it() {
    for method in ["windows.switchSpace", "spaces.switch"] {
        let (mut b, [home, work], [home_space, _]) = two(true);
        let params = json!({"windowId": work, "spaceId": home_space});
        let done = dispatch_store_method(&mut b, method, &params, &Default::default())
            .unwrap()
            .unwrap();
        assert!(done.value.to_string().contains(&home), "{}", done.value);
        assert_eq!(b.ui.focused_window_id.as_ref(), Some(&home));
    }
}

#[test]
fn focusing_a_space_opens_its_window_when_none_is_open() {
    let (mut b, [home, work], [_, work_space]) = two(true);
    b.close_window(&work);
    b.close_window(&home);
    let profile_id = work_space.clone();
    mac::run(&mut b, Command::FocusProfile { profile_id }).unwrap();
    let front = b.ui.focused_window_id.clone().unwrap();
    assert_eq!(b.windows[&front].space_id, work_space);
}

#[test]
fn a_window_has_no_spaces_beside_it_to_swipe_to() {
    let beside = |b: &Browser| -> Vec<usize> {
        Windows::default()
            .plan(b)
            .iter()
            .filter_map(|op| match op {
                WindowOp::Profile { neighbours, .. } => Some(neighbours.len()),
                _ => None,
            })
            .collect()
    };
    assert!(beside(&two(true).0).is_empty());
    assert_eq!(beside(&two(false).0), [1, 1]);
}
