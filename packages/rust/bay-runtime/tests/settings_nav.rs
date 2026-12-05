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
    assert_eq!(search("").iter().map(Vec::len).sum::<usize>(), 17);
    let found: Vec<&str> = search("cookies").remove(0).iter().map(|i| i.id).collect();
    assert_eq!(found, ["privacy"]);
    assert_eq!(search("TAB").remove(0)[0].id, "tabs");
    assert_eq!(item_of("privacy").title, "Privacy");
}

#[test]
fn the_sidebar_lists_the_panes_in_the_react_order() {
    let ids: Vec<Vec<&str>> = search("")
        .iter()
        .map(|s| s.iter().map(|i| i.id).collect())
        .collect();
    assert_eq!(
        ids,
        [
            vec![
                "general",
                "search",
                "appearance",
                "tabs",
                "sync",
                "shortcuts"
            ],
            vec![
                "spaces",
                "liveFolders",
                "links",
                "engines",
                "passwords",
                "autofill",
                "privacy",
                "extensions",
                "plugins",
                "calendar",
                "advanced",
            ],
        ]
    );
    assert_eq!(item_of("engines").icon, "safari.fill");
}

#[test]
fn a_search_finds_single_settings_titles_first() {
    use bay_runtime::settings_nav::{find_settings, settings};
    assert!(settings().len() > 80);
    assert!(
        settings().iter().any(|e| e.pane == "engines"),
        "WebKit's engine settings are searchable"
    );
    assert!(find_settings("w").is_empty(), "one letter finds nothing");
    let found: Vec<&str> = find_settings("warn quit")
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(found, ["general.warnBeforeQuitting"]);
    let dark = find_settings("dark");
    assert_eq!(dark[0].pane, "appearance", "found by its words");
    assert!(find_settings("calculator")[0].title == "Calculator");
    let diagnostics = find_settings("crash reports");
    assert_eq!(diagnostics[0].id, "privacy.diagnostics");
    assert_eq!(diagnostics[0].title, "Crash reports and usage");
    assert!(find_settings("xyzzy plugh").is_empty());
}

#[test]
fn a_dragged_space_lands_between_the_rows() {
    use bay_runtime::settings_nav::reordered;
    let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(reordered(&ids, "a", 3), ["b", "c", "a"]);
    assert_eq!(reordered(&ids, "c", 0), ["c", "a", "b"]);
    assert_eq!(reordered(&ids, "b", 1), ["a", "b", "c"]);
    assert_eq!(reordered(&ids, "b", 2), ["a", "b", "c"]);
    assert_eq!(reordered(&ids, "x", 0), ["a", "b", "c"]);
}

#[test]
fn engine_settings_have_a_sidebar_destination_and_searchable_controls() {
    use bay_runtime::settings_nav::find_settings;
    assert_eq!(item_of("engines").title, "Engines");
    let mut nav = Nav::default();
    nav.go("engines", None);
    assert_eq!(nav.pane, "engines");
    assert!(
        find_settings("bring sign-ins")
            .iter()
            .any(|e| e.id == "engines.engineSignIns")
    );
}
