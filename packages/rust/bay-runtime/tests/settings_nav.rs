//! The settings window's panes and Back and Forward (components/settings/SettingsWindow.tsx, windows.ts).

use bay_runtime::settings_nav::{Nav, item_of, search};

#[test]
fn back_and_forward_walk_the_panes_seen() {
    let mut nav = Nav::default();
    assert_eq!(nav.pane, "general");
    assert!(!nav.can_go_back());
    nav.go("tabs", None);
    nav.go("spaces", Some("work"));
    nav.go("spaces", Some("work"));
    nav.go_back();
    assert_eq!((nav.pane.as_str(), nav.space_id.as_deref()), ("tabs", None));
    nav.go_back();
    assert_eq!(nav.pane, "general");
    assert!(nav.can_go_forward());
    nav.go_forward();
    nav.go_forward();
    assert_eq!(
        (nav.pane.as_str(), nav.space_id.as_deref()),
        ("spaces", Some("work"))
    );
    nav.go_back();
    nav.go("search", None);
    assert!(!nav.can_go_forward(), "a new pane drops Forward");
    nav.go("nowhere", None);
    assert_eq!(nav.pane, "general", "an unknown pane is General");
}

#[test]
fn a_search_finds_panes_by_title_and_words() {
    assert_eq!(search("").iter().map(Vec::len).sum::<usize>(), 16);
    let found: Vec<&str> = search("cookies").remove(0).iter().map(|i| i.id).collect();
    assert_eq!(found, ["privacy"]);
    assert_eq!(search("TAB").remove(0)[0].id, "tabs");
    assert_eq!(item_of("privacy").title, "Privacy");
}
