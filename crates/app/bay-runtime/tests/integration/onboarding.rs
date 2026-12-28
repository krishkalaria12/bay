//! What Set up Bay's steps set in the store (bay_runtime::onboarding): the look, the search engine, pinned sites.

use std::cell::Cell;

use bay_runtime::onboarding::*;
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow};

fn browser() -> (Browser, String) {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow::default());
    (b, w)
}

#[test]
fn skip_puts_the_look_back() {
    let (mut b, w) = browser();
    let before = look_of(&b, &w);
    let space = before.space_id.clone().unwrap();
    pick_color(&mut b, &space, Some("green"));
    pick_layout(&mut b, &w, "top");
    pick_appearance(&mut b, "dark");
    assert_eq!(
        personalize_picked(&b, &w),
        ["Green theme", "Tabs along the top", "Always dark"]
    );
    restore_look(&mut b, &w, &before);
    assert_eq!(look_of(&b, &w), before);
    pick_color(&mut b, &space, None);
    assert!(is_bay_theme(
        b.spaces[&space].theme.as_ref().and_then(Option::as_ref)
    ));
    assert_eq!(personalize_picked(&b, &w)[0], "Bay theme");
}

#[test]
fn search_sets_the_engine_and_what_a_word_does() {
    let (mut b, _) = browser();
    let lines = apply_search(&mut b, "duckduckgo", "search");
    assert_eq!(b.settings.str("searchEngine"), Some("duckduckgo"));
    assert_eq!(b.settings.str("commandBarPreference"), Some("search"));
    assert_eq!(
        lines,
        ["Search with DuckDuckGo", "Typing a word searches for it"]
    );
}

#[test]
fn pinning_skips_whats_pinned_and_keeps_the_shown_tab() {
    let (mut b, w) = browser();
    let shown = b.active_tab_id(&w, None);
    pin_sites(&mut b, &w, &["gmail".into(), "github".into()]);
    pin_sites(&mut b, &w, &["github".into()]);
    let pinned: Vec<&str> = b
        .tabs
        .values()
        .filter(|t| t.pinned)
        .map(|t| t.url.as_str())
        .collect();
    assert_eq!(pinned.len(), 2);
    assert!(pinned.contains(&"https://github.com/"));
    assert_eq!(b.active_tab_id(&w, None), shown);
}

#[test]
fn fresh_setup_uses_sidebar_and_system_appearance_and_preserves_existing_choices() {
    let (mut b, w) = browser();
    let look = look_of(&b, &w);
    assert_eq!(look.tab_layout, "sidebar");
    assert_eq!(look.appearance, "auto");
    assert_eq!(b.settings.str("addressBar"), Some("sidebar"));
    assert!(b.windows[&w].sidebar_open);
    pick_layout(&mut b, &w, "top");
    pick_appearance(&mut b, "light");
    let existing = look_of(&b, &w);
    assert_eq!(existing.tab_layout, "top");
    assert_eq!(existing.appearance, "light");
}

#[test]
fn check_in_only_applies_when_requesting_a_new_default() {
    assert!(trial_patch(false, true, 500.).is_none());
    assert!(trial_patch(true, false, 500.).is_none());
    assert_eq!(
        trial_patch(true, true, 500.).unwrap()["defaultBrowserTrialStartedAt"],
        500.
    );
    let doc = patched(
        None,
        &serde_json::json!({"completedAt":10,"quickStart":true}),
    );
    assert_eq!(
        at_launch(Some(&doc), false, false, false),
        AtLaunch::Nothing
    );
    assert_eq!(
        system_picked(Some(false), true, false, false),
        ["Bay wasn’t set as your default browser"]
    );
    assert_eq!(
        system_picked(Some(true), false, true, false),
        ["Bay is your default browser", "In your Dock"]
    );
    assert_eq!(
        system_picked(Some(true), true, false, false),
        ["Default browser with a 7-day check-in"]
    );
    assert!(system_picked(None, true, false, false).is_empty());
}
