//! The window plan against the store: lib/nativeWindows.ts and lib/shellService.ts's syncWindows and window events.

use std::cell::Cell;

use bay_runtime::{Saver, WindowOp, Windows};
use bay_state::store::{Clock, CreateWindow};
use bay_state::{Browser, DataDir};

fn browser() -> Browser {
    Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    )
}

fn window(b: &mut Browser, url: &str) -> String {
    b.create_window(CreateWindow {
        url: Some(url.into()),
        ..Default::default()
    })
}

fn opened(ops: &[WindowOp]) -> Vec<(String, bool)> {
    ops.iter()
        .filter_map(|op| match op {
            WindowOp::Open(spec) => Some((spec.id.clone(), spec.focus)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_focused_window_opens_last_and_key() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let two = window(&mut b, "https://b.com");
    b.set_focused_window(&one);
    let mut windows = Windows::default();
    let ops = windows.plan(&b);
    assert_eq!(opened(&ops), [(two, false), (one, true)]);
    assert!(windows.plan(&b).is_empty());
}

#[test]
fn a_window_is_named_by_its_space_and_tab() {
    let mut b = browser();
    let w = window(&mut b, "https://www.wikipedia.org/wiki/Bay");
    let mut windows = Windows::default();
    let ops = windows.plan(&b);
    let WindowOp::Open(spec) = &ops[0] else {
        panic!("{ops:?}")
    };
    assert_eq!(spec.title, "Personal — wikipedia.org");
    let tab = b.active_tab_id(&w, None).unwrap();
    b.navigated(&tab, "https://example.com/", "Example", Default::default());
    assert_eq!(
        windows.plan(&b),
        [WindowOp::Title {
            id: w,
            title: "Personal — example.com".into()
        }]
    );
}

#[test]
fn a_window_the_platform_closed_leaves_the_store_but_not_while_quitting() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let two = window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.closed(&mut b, &one, true);
    assert!(b.windows.contains_key(&one), "the session keeps it");
    windows.closed(&mut b, &two, false);
    assert!(!b.windows.contains_key(&two));
    assert!(
        !windows
            .plan(&b)
            .iter()
            .any(|op| matches!(op, WindowOp::Close { .. })),
        "nothing to close twice"
    );
}

#[test]
fn a_window_the_store_closed_closes() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    b.close_window(&one);
    assert!(windows.plan(&b).contains(&WindowOp::Close { id: one }));
}

#[test]
fn focus_from_the_platform_is_not_sent_back() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    window(&mut b, "https://b.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.focused(&mut b, &one);
    assert_eq!(b.ui.focused_window_id.as_deref(), Some(one.as_str()));
    assert!(windows.plan(&b).is_empty());
}

#[test]
fn a_moved_window_keeps_its_frame() {
    let mut b = browser();
    let w = window(&mut b, "https://a.com");
    let mut windows = Windows::default();
    windows.plan(&b);
    windows.moved(&mut b, &w, [100.0, 80.0, 1200.0, 800.0]);
    let saved = b.windows[&w].frame.unwrap().map(|v| v.0);
    assert_eq!(saved, [100.0, 80.0, 1200.0, 800.0]);
}

#[test]
fn a_space_switch_shows_its_profile() {
    let mut b = browser();
    let w = window(&mut b, "https://a.com");
    let work = b.create_space("Work", None, None, None, None);
    let mut windows = Windows::default();
    windows.plan(&b);
    b.switch_space(&w, &work);
    let ops = windows.plan(&b);
    let profile = b.engine_profile(&work);
    assert!(
        ops.iter().any(
            |op| matches!(op, WindowOp::Profile { id, profile: p, .. } if *id == w && *p == profile)
        ),
        "{ops:?}"
    );
}

#[test]
fn the_session_saves_once_the_store_is_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::new(DataDir::new(dir.path()));
    saver.changed(&b);
    assert!(!saver.tick(&b).unwrap(), "not yet");
    b.advance(800.0);
    assert!(saver.tick(&b).unwrap());
    assert!(dir.path().join("session.json").exists());
    saver.changed(&b);
    b.advance(800.0);
    assert!(
        !saver.tick(&b).unwrap(),
        "the same session isn't written again"
    );
}
