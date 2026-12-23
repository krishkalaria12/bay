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
fn only_a_sole_window_the_session_keeps_quits_with_it() {
    use bay_runtime::windows::is_last_kept;
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    assert!(is_last_kept(&b, &one));
    assert!(!is_last_kept(&b, "gone"));
    let two = window(&mut b, "https://b.com");
    assert!(!is_last_kept(&b, &one), "another window stays open");
    b.close_window(&two);
    assert!(is_last_kept(&b, &one));
    b.close_window(&one);
    let private = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    assert!(
        !is_last_kept(&b, &private),
        "a private window closes for good"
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
fn an_unreadable_session_never_enables_the_saver() {
    for original in [
        b"{\"version\":2,\"tabs\":[".as_slice(),
        b"{\"version\":2,\"tabs\":[{}]}".as_slice(),
        b"\xff".as_slice(),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let dir = DataDir::new(scratch.path());
        let path = dir.path("session.json").unwrap();
        std::fs::write(&path, original).unwrap();
        let mut b = browser();
        assert!(Saver::launch(&mut b, dir).is_err());
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    let scratch = tempfile::tempdir().unwrap();
    let dir = DataDir::new(scratch.path());
    let mut b = browser();
    let mut saver = Saver::launch(&mut b, dir.clone()).unwrap();
    window(&mut b, "https://new-session.example/");
    assert!(saver.flush(&b).unwrap());
    assert!(
        dir.read("session.json")
            .unwrap()
            .unwrap()
            .contains("https://new-session.example/")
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

#[test]
fn a_background_saver_writes_off_the_thread_and_quitting_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = browser();
    window(&mut b, "https://a.com");
    let mut saver = Saver::in_background(DataDir::new(dir.path()));
    saver.changed(&b);
    b.advance(800.0);
    assert!(saver.tick(&b).unwrap(), "handed to the writer");
    assert!(
        !saver.flush(&b).unwrap(),
        "the queued session hasn't changed"
    );
    let saved = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
    assert!(
        saved.contains("https://a.com"),
        "quitting waits for the queued save"
    );
    window(&mut b, "https://b.com");
    assert!(
        saver.flush(&b).unwrap(),
        "quitting writes what changed since"
    );
    let saved = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
    assert!(saved.contains("https://b.com"), "the last document wins");
    saver.changed(&b);
    b.advance(800.0);
    assert!(
        !saver.tick(&b).unwrap(),
        "the same session isn't written again"
    );
}

#[test]
fn a_tab_dragged_out_opens_a_window_at_the_pointer_or_joins_the_one_under_it() {
    use bay_state::number::JsNumber;
    let mut b = browser();
    let one = b.create_window(CreateWindow {
        url: Some("https://a.com".into()),
        frame: Some([0., 0., 1000., 800.].map(JsNumber)),
        ..Default::default()
    });
    let tab = b
        .new_tab(
            &one,
            bay_state::store::NewTab {
                url: Some("https://b.com".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let two = b.create_window(CreateWindow {
        url: Some("https://c.com".into()),
        frame: Some([1200., 0., 800., 600.].map(JsNumber)),
        ..Default::default()
    });
    b.ui.focus_order = vec![two.clone(), one.clone()];

    // Let go over the second window: the tab moves there.
    let to = bay_runtime::windows::drop_tabs_outside(
        &mut b,
        std::slice::from_ref(&tab),
        &one,
        1400.,
        500.,
    );
    assert_eq!(to.as_deref(), Some(two.as_str()));
    assert_eq!(b.tabs[&tab].window_id, two);

    // Let go over nothing: a new window, the dragging window's size, its corner near the pointer.
    let back = b.active_tab_id(&two, None).unwrap();
    let made = bay_runtime::windows::drop_tabs_outside(
        &mut b,
        std::slice::from_ref(&back),
        &two,
        900.,
        100.,
    )
    .expect("a new window");
    assert!(made != one && made != two);
    let frame = b.windows[&made].frame.expect("placed").map(|v| v.0);
    assert_eq!(
        frame,
        [1200. + 900. - 90., 600. - 100. - 600. + 70., 800., 600.]
    );
}

#[test]
fn a_window_dragging_out_its_only_tab_keeps_it() {
    let mut b = browser();
    let one = window(&mut b, "https://a.com");
    let tab = b.active_tab_id(&one, None).unwrap();
    assert_eq!(
        bay_runtime::windows::drop_tabs_outside(&mut b, &[tab], &one, -50., 10.),
        None
    );
}
