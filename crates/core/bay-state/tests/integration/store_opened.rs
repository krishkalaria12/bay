//! What counts as opened for usage counts: regular tabs, windows and spaces, once each, as they open.

use crate::support;

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, Tally};
use support::browser;

fn tally(tabs: usize, windows: usize, spaces: usize) -> Tally {
    Tally {
        tabs,
        windows,
        spaces,
    }
}

fn open(b: &mut Browser, window: &str, url: &str) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some(url.into()),
            ..Default::default()
        },
    )
    .unwrap()
}

/// A window on one page.
fn setup() -> (Browser, String, String) {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        url: Some("https://a.com".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    (b, w, tab)
}

#[test]
fn a_tab_window_or_space_counts_once_as_it_opens_and_closing_takes_nothing_back() {
    let (mut b, w, _) = setup();
    assert_eq!(b.opened(), tally(1, 1, 0));
    let quick = open(&mut b, &w, "https://b.com");
    b.close_tab(&quick);
    assert_eq!(b.opened(), tally(2, 1, 0));
    assert_eq!(b.regular_counts().tabs, 1);
    let work = b.create_space("Work", None, None, None, None);
    // The blank tab an empty space shows wasn't opened by anyone.
    b.switch_space(&w, &work);
    assert_eq!(b.opened(), tally(2, 1, 1));
}

#[test]
fn private_tabs_and_windows_never_count() {
    let (mut b, _, _) = setup();
    let (opened, there) = (b.opened(), b.regular_counts());
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://secret.com".into()),
        ..Default::default()
    });
    let tab = open(&mut b, &private, "https://secret.com/2");
    assert_eq!(b.opened(), opened);
    assert_eq!(b.regular_counts(), there);
    b.open_peek(&tab, "https://secret.com/3", None, None)
        .unwrap();
    b.keep_peek(&private);
    b.close_window(&private);
    assert_eq!(b.opened(), opened);
    assert_eq!(b.regular_counts(), there);
}

#[test]
fn a_peek_counts_only_once_it_is_kept_as_a_tab() {
    let (mut b, w, tab) = setup();
    let (opened, there) = (b.opened(), b.regular_counts());
    b.open_peek(&tab, "https://a.com/story", None, None)
        .unwrap();
    assert_eq!((b.opened(), b.regular_counts()), (opened, there));
    b.close_peek(&w);
    assert_eq!((b.opened(), b.regular_counts()), (opened, there));
    b.open_peek(&tab, "https://a.com/story", None, None)
        .unwrap();
    b.keep_peek(&w);
    assert_eq!(b.opened().tabs, opened.tabs + 1);
    assert_eq!(b.regular_counts().tabs, there.tabs + 1);
    b.activate(&tab, Some(&w));
    b.open_peek(&tab, "https://a.com/other", None, None)
        .unwrap();
    b.split_peek(&w);
    assert_eq!(b.opened().tabs, opened.tabs + 2);
}

#[test]
fn a_restored_session_and_moves_count_nothing_and_a_moved_tab_opens_only_its_window() {
    let (mut b, w, tab) = setup();
    open(&mut b, &w, "https://b.com");
    let mut next = browser();
    next.hydrate(b.to_session(), true);
    // The two saved, and the blank one a launch starts on.
    assert_eq!(next.regular_counts().tabs, 3);
    assert_eq!(next.opened(), Tally::default());

    let before = b.opened();
    let work = b.create_space("Work", None, None, None, None);
    b.move_tab_to_space(&tab, &work, Some(&w));
    assert_eq!(b.opened().tabs, before.tabs);
    b.move_tabs_to_window(&[tab], None);
    assert_eq!(b.opened(), tally(before.tabs, before.windows + 1, 1));
}

// c995efdfc: a private window can be focused while a regular peek is kept,
// and replacing a peek can leave a delayed dismissal for its old child.
#[test]
fn concurrent_peeks_count_only_regular_promotions() {
    for regular_action in 0..3 {
        for private_action in 0..3 {
            for private_first in [false, true] {
                let (mut b, main, opener) = setup();
                let (mut opened, mut current) = (b.opened(), b.regular_counts());
                let private = b.create_window(CreateWindow {
                    incognito: true,
                    url: Some("https://private.example".into()),
                    ..Default::default()
                });
                let secret = b.active_tab_id(&private, None).unwrap();
                let mut actions = [
                    (&main, opener, regular_action),
                    (&private, secret, private_action),
                ];
                for (_, tab, _) in &actions {
                    let old = b
                        .open_peek(tab, "https://example.com/old", None, None)
                        .unwrap();
                    b.open_peek(tab, "https://example.com/new", None, None)
                        .unwrap();
                    b.close_peek_tab(&old);
                    assert_eq!((b.opened(), b.regular_counts()), (opened, current));
                }
                if private_first {
                    actions.reverse();
                }
                for (window, _, action) in actions {
                    let child = b.shown_peek(window).unwrap().tab_id.clone();
                    match action {
                        0 => b.close_peek(window),
                        1 => {
                            b.keep_peek(window).unwrap();
                        }
                        _ => b.split_peek(window),
                    }
                    b.close_peek_tab(&child);
                    assert_eq!(b.tabs.contains_key(&child), action != 0);
                    if window == &main && action != 0 {
                        opened.tabs += 1;
                        current.tabs += 1;
                    }
                    assert_eq!((b.opened(), b.regular_counts()), (opened, current));
                }
            }
        }
    }
}
