//! What the store tests share: a browser on a test clock, and the address rules the tests rely on.

#![allow(dead_code)]

use std::cell::Cell;
use std::path::PathBuf;

pub use bay_state::store::resolve_typed as resolve;
use bay_state::store::{Clock, CreateWindow, NewTab};
use bay_state::{Browser, DataDir};

/// When the tests' clock starts, in milliseconds since 1970.
pub const NOW: f64 = 1_764_000_000_000.0;

/// A browser with one space, no windows and a clock that moves only when a test moves it.
pub fn browser() -> Browser {
    Browser::with_clock(resolve, Clock::Manual(Cell::new(NOW)))
}

pub fn ids(list: &[&String]) -> Vec<String> {
    list.iter().map(|id| (*id).clone()).collect()
}

pub fn fixtures(name: &str) -> DataDir {
    DataDir::new(
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo manifest directory"))
            .join("tests/fixtures")
            .join(name),
    )
}

pub fn open(b: &mut Browser, window: &str, url: &str) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some(url.into()),
            ..Default::default()
        },
    )
    .unwrap()
}

pub fn background_tab(b: &mut Browser, window: &str, index: usize) -> String {
    b.new_tab(
        window,
        NewTab {
            url: Some(format!("https://page.test/{index}")),
            background: true,
            ..Default::default()
        },
    )
    .unwrap()
}

pub fn window_with_tabs(count: usize) -> (Browser, String, Vec<String>) {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        url: Some("https://page.test/0".into()),
        ..Default::default()
    });
    let mut ids = vec![b.active_tab_id(&window, None).unwrap()];
    ids.extend((1..count).map(|i| background_tab(&mut b, &window, i)));
    (b, window, ids)
}
