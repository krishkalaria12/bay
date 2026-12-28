//! One window per space: each main window holds one space's tabs, whatever opens, moves or comes back.

use crate::support;

use bay_state::store::{CreateWindow, NewTab};
use bay_state::{Browser, DataDir};
use serde_json::json;
use support::browser;

const HOME: &str = bay_state::store::DEFAULT_SPACE_ID;

fn turn(b: &mut Browser, on: bool) {
    b.update_settings([("oneWindowPerSpace".to_owned(), json!(on))]);
}

fn window(b: &mut Browser, space: &str, url: &str) -> String {
    b.create_window(CreateWindow {
        url: Some(url.into()),
        space_id: Some(space.into()),
        ..Default::default()
    })
}

fn tab(b: &mut Browser, window: &str, space: &str, url: &str, background: bool) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some(url.into()),
            space_id: Some(space.into()),
            background,
            ..Default::default()
        },
    )
    .unwrap()
}

fn space(b: &mut Browser, name: &str) -> String {
    b.create_space(name, None, None, None, None)
}

fn main_windows(b: &Browser) -> Vec<&str> {
    b.window_order
        .iter()
        .filter(|w| !b.windows[*w].incognito && !b.windows[*w].is_small())
        .map(String::as_str)
        .collect()
}

fn on_space<'a>(b: &'a Browser, space: &str) -> Vec<&'a str> {
    main_windows(b)
        .into_iter()
        .filter(|w| b.windows[*w].space_id == space)
        .collect()
}

fn focused(b: &Browser) -> &str {
    b.ui.focused_window_id.as_deref().unwrap()
}

/// What the setting promises: no main window has another space's page, or shows one.
fn check(b: &Browser, after: &str) {
    for t in b.tabs.values() {
        let Some(w) = b.windows.get(&t.window_id) else {
            continue;
        };
        if w.incognito || w.is_small() {
            continue;
        }
        assert_eq!(t.space_id, w.space_id, "{} after {after}", t.url);
    }
    for w in main_windows(b) {
        let own = &b.windows[w].space_id;
        assert!(b.spaces.contains_key(own), "after {after}");
        assert_eq!(b.window_spaces(w), std::slice::from_ref(own));
        if let Some(shown) = b.active_tab_id(w, None) {
            assert_eq!(&b.tabs[&shown].space_id, own, "shown after {after}");
        }
    }
}

/// The setting on: a window on each space, Work's in front, and two pages in each.
struct Two {
    home: String,
    work: String,
    work_space: String,
    a: String,
    c: String,
}

fn setup() -> (Browser, Two) {
    let mut b = browser();
    let work_space = space(&mut b, "Work");
    let home = window(&mut b, HOME, "https://a.com");
    let a = b.active_tab_id(&home, None).unwrap();
    tab(&mut b, &home, HOME, "https://b.com", true);
    turn(&mut b, true);
    let work = window(&mut b, &work_space, "https://c.com");
    let c = b.active_tab_id(&work, None).unwrap();
    tab(&mut b, &work, &work_space, "https://d.com", true);
    check(&b, "setup");
    (
        b,
        Two {
            home,
            work,
            work_space,
            a,
            c,
        },
    )
}

/// One window with two pages on each of two spaces, showing the first space's.
fn mixed() -> (Browser, String, String) {
    let mut b = browser();
    let work = space(&mut b, "Work");
    let w = window(&mut b, HOME, "https://a.com");
    tab(&mut b, &w, HOME, "https://b.com", true);
    b.switch_space(&w, &work);
    tab(&mut b, &w, &work, "https://c.com", false);
    tab(&mut b, &w, &work, "https://d.com", false);
    b.switch_space(&w, HOME);
    (b, w, work)
}

#[test]
fn it_is_off_until_asked_for() {
    let (b, w, _) = mixed();
    assert!(!b.one_window_per_space());
    assert_eq!(b.windows.len(), 1);
    assert_eq!(b.window_spaces(&w).len(), 2);
}

#[test]
fn turning_it_on_splits_a_mixed_window_and_off_leaves_the_windows() {
    let (mut b, w, work) = mixed();
    let tabs = b.tabs.len();
    turn(&mut b, true);
    check(&b, "turning it on");
    assert_eq!(b.windows.len(), 2);
    assert_eq!(b.windows[&w].space_id, HOME);
    let other = on_space(&b, &work)[0].to_owned();
    let shown = b.active_tab_id(&other, None).unwrap();
    assert_eq!(b.tabs[&shown].url, "https://d.com", "as it was left");
    assert_eq!(focused(&b), w, "the new window opens behind");
    assert_eq!(b.tabs.len(), tabs, "no page is lost or added");

    let before = b.window_order.clone();
    turn(&mut b, false);
    assert_eq!(b.window_order, before);
}

#[test]
fn a_mixed_session_is_split_when_it_comes_back() {
    let (mut b, _, work) = mixed();
    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    b.settings.0.insert("oneWindowPerSpace".into(), json!(true));
    b.to_session().save(&dir).unwrap();
    b.launch(&dir, false).unwrap();
    assert!(b.one_window_per_space(), "the setting is saved");
    check(&b, "a launch");
    assert_eq!(on_space(&b, HOME).len(), 1);
    assert_eq!(on_space(&b, &work).len(), 1);
}

#[test]
fn switching_brings_the_spaces_latest_window_forward_or_opens_one() {
    let (mut b, t) = setup();
    let second = window(&mut b, HOME, "https://e.com");
    b.set_focused_window(&t.work);
    b.switch_space(&t.work, HOME);
    assert_eq!(focused(&b), second);
    assert_eq!(b.window_showing(&t.work, HOME), second);
    assert_eq!(
        b.windows[&t.work].space_id, t.work_space,
        "it keeps its own"
    );

    let play = space(&mut b, "Play");
    b.switch_space(&t.work, &play);
    assert_eq!(on_space(&b, &play), [focused(&b)]);
    assert!(b.active_tab_id(focused(&b), None).is_some());
    check(&b, "a switch");
}

#[test]
fn a_new_window_keeps_to_the_space_in_front() {
    let (mut b, t) = setup();
    let id = b.create_window(CreateWindow::default());
    assert_eq!(b.windows[&id].space_id, t.work_space);
    assert_eq!(on_space(&b, &t.work_space).len(), 2);
    check(&b, "a new window");
}

#[test]
fn a_tab_opened_for_another_space_opens_in_its_window() {
    let (mut b, t) = setup();
    let id = tab(&mut b, &t.work, HOME, "https://e.com", false);
    assert_eq!(b.tabs[&id].window_id, t.home);
    assert_eq!(focused(&b), t.home);

    b.set_focused_window(&t.work);
    let id = tab(&mut b, &t.work, HOME, "https://f.com", true);
    assert_eq!(b.tabs[&id].window_id, t.home);
    assert_eq!(focused(&b), t.work, "a background tab stays behind");
    check(&b, "new tabs");
}

#[test]
fn moving_a_tab_to_a_space_shows_it_in_that_spaces_window() {
    let (mut b, t) = setup();
    b.move_tab_to_space(&t.c, HOME, Some(&t.work));
    assert_eq!(b.tabs[&t.c].window_id, t.home);
    assert_eq!(b.active_tab_id(&t.home, None).as_ref(), Some(&t.c));
    assert_eq!(focused(&b), t.home);

    let play = space(&mut b, "Play");
    b.move_tab_to_space(&t.a, &play, Some(&t.home));
    assert_eq!(on_space(&b, &play), [focused(&b)]);
    assert_eq!(b.tabs[&t.a].window_id, focused(&b));
    check(&b, "moves");
}

#[test]
fn a_tab_dropped_on_another_spaces_window_joins_that_space() {
    let (mut b, t) = setup();
    b.move_tabs_to_window(std::slice::from_ref(&t.c), Some(&t.home));
    assert_eq!(b.tabs[&t.c].space_id, HOME);
    assert_eq!(b.tabs[&t.c].window_id, t.home);
    assert_eq!(focused(&b), t.home);
    check(&b, "a drop");
}

#[test]
fn moving_away_or_closing_the_last_tab_closes_the_window() {
    let (mut b, t) = setup();
    let lone = window(&mut b, HOME, "https://e.com");
    let e = b.active_tab_id(&lone, None).unwrap();
    // Its space's other tabs are the first window's, so this one has just the one.
    b.close_tab(&e);
    assert!(!b.windows.contains_key(&lone));
    assert!(b.windows.contains_key(&t.home));

    let left: Vec<String> = b.view_tab_ids(&t.work, None);
    for id in left {
        b.move_tab_to_space(&id, HOME, Some(&t.work));
    }
    assert!(!b.windows.contains_key(&t.work));
    check(&b, "closing");
}

#[test]
fn closing_the_other_tabs_keeps_the_window() {
    let (mut b, t) = setup();
    let ids = b.view_tab_ids(&t.work, None);
    b.close_other_tabs(&ids);
    assert!(b.windows.contains_key(&t.work));
    check(&b, "closing the others");
}

#[test]
fn only_windows_on_the_same_space_merge() {
    let (mut b, t) = setup();
    let second = window(&mut b, &t.work_space, "https://e.com");
    b.merge_all_windows(&t.work);
    assert!(!b.windows.contains_key(&second));
    assert!(b.windows.contains_key(&t.home));
    check(&b, "a merge");
}

#[test]
fn deleting_a_space_and_undoing_a_close_keep_to_it() {
    let (mut b, t) = setup();
    b.close_window(&t.work);
    b.reopen_closed_window();
    check(&b, "reopening a window");
    assert_eq!(on_space(&b, &t.work_space).len(), 1);
    b.close_tab(&t.c);
    b.reopen_closed(Some(&t.home));
    check(&b, "reopening a tab");
    b.delete_space(&t.work_space);
    check(&b, "deleting a space");
}

#[test]
fn private_windows_and_little_bay_are_as_ever() {
    let (mut b, t) = setup();
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://p.com".into()),
        ..Default::default()
    });
    assert!(b.window_spaces(&private).is_empty());
    let page = b.active_tab_id(&private, None).unwrap();
    b.close_tab(&page);
    assert!(b.windows.contains_key(&t.home) && b.windows.contains_key(&t.work));
    check(&b, "a private window");
}

/// A small deterministic generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % bound.max(1) as u64) as usize
    }

    fn pick(&mut self, from: &[String]) -> Option<String> {
        (!from.is_empty()).then(|| from[self.below(from.len())].clone())
    }
}

#[test]
fn no_run_of_edits_mixes_a_window() {
    for seed in 0..150 {
        let mut rng = Rng(seed);
        let (mut b, ..) = mixed();
        space(&mut b, "Play");
        turn(&mut b, true);
        let mut done = Vec::new();
        for step in 0..40 {
            let windows = b.window_order.clone();
            let tabs: Vec<String> = b.tabs.keys().cloned().collect();
            let Some(w) = rng.pick(&windows) else {
                window(&mut b, HOME, "https://again.com");
                continue;
            };
            let to = rng.pick(&b.space_order.clone()).unwrap();
            let t = rng.pick(&tabs);
            let op = rng.below(18);
            done.push(op);
            match (op, t) {
                (0, _) => b.switch_space(&w, &to),
                (1, _) => {
                    let url = format!("https://s{step}.com");
                    b.new_tab(
                        &w,
                        NewTab {
                            url: Some(url),
                            space_id: Some(to),
                            background: rng.below(2) == 0,
                            ..Default::default()
                        },
                    );
                }
                (2, Some(t)) => b.activate(&t, Some(&w)),
                (3, Some(t)) => b.move_tab_to_space(&t, &to, Some(&w)),
                (4, Some(t)) => {
                    b.move_tabs_to_window(&[t], Some(&w));
                }
                (5, Some(t)) => {
                    b.move_tabs_to_window(&[t], None);
                }
                (6, Some(t)) => b.close_tab(&t),
                (7, _) if windows.len() > 1 => b.close_window(&w),
                (8, _) => {
                    b.reopen_closed(Some(&w));
                }
                (9, _) => {
                    b.reopen_closed_window();
                }
                (10, Some(t)) => b.toggle_pin(&t),
                (11, Some(t)) => {
                    b.create_group(&[t], None, None, None);
                }
                (12, _) => b.merge_all_windows(&w),
                (13, _) if b.spaces.len() > 2 => b.delete_space(&to),
                (14, _) if b.spaces.len() < 4 => {
                    space(&mut b, "More");
                }
                (15, Some(t)) => {
                    b.duplicate_tab(&t);
                }
                (16, Some(t)) => b.show_tab(&t, &w),
                (17, Some(t)) => {
                    if let Some(on) = b.active_tab_id(&w, None) {
                        b.create_split(&[on, t], "horizontal");
                    }
                }
                _ => {}
            }
            check(&b, &format!("seed {seed}, edits {done:?}"));
        }
    }
}
