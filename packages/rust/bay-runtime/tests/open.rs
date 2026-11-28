//! components/bookmarks/actions.ts openUrl and openModeFor.

use std::cell::Cell;

use bay_runtime::open::{OpenMode, open_mode_for, open_url};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow};

fn browser() -> (Browser, String, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some("https://a.com".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    (b, w, tab)
}

#[test]
fn modifiers_pick_the_mode() {
    assert_eq!(open_mode_for(false, false, false, false), OpenMode::Current);
    assert_eq!(
        open_mode_for(true, false, false, false),
        OpenMode::Background
    );
    assert_eq!(
        open_mode_for(true, true, false, false),
        OpenMode::Foreground
    );
    assert_eq!(
        open_mode_for(false, false, false, true),
        OpenMode::Background
    );
    assert_eq!(open_mode_for(false, false, true, false), OpenMode::Split);
    assert_eq!(open_mode_for(false, true, false, false), OpenMode::Window);
}

#[test]
fn each_mode_opens_where_it_says() {
    let (mut b, w, tab) = browser();
    open_url(&mut b, "https://b.com", Some(&w), OpenMode::Current);
    assert_eq!(b.tabs[&tab].destination(), "https://b.com");

    open_url(&mut b, "https://c.com", Some(&w), OpenMode::Background);
    assert_eq!(
        b.active_tab_id(&w, None).as_deref(),
        Some(tab.as_str()),
        "behind"
    );
    let behind = b
        .tabs
        .values()
        .find(|t| t.destination() == "https://c.com")
        .unwrap();
    assert_eq!(behind.opener_id.as_deref(), Some(tab.as_str()));

    open_url(&mut b, "https://d.com", Some(&w), OpenMode::Foreground);
    let shown = b.active_tab_id(&w, None).unwrap();
    assert_eq!(b.tabs[&shown].destination(), "https://d.com");

    open_url(&mut b, "https://e.com", Some(&w), OpenMode::Split);
    assert!(
        b.split_of(&b.active_tab_id(&w, None).unwrap()).is_some(),
        "a pane beside it"
    );

    let before = b.windows.len();
    open_url(&mut b, "https://f.com", Some(&w), OpenMode::Window);
    open_url(&mut b, "https://g.com", Some(&w), OpenMode::Incognito);
    assert_eq!(b.windows.len(), before + 2);
    assert!(b.windows.values().any(|w| w.incognito));
}
