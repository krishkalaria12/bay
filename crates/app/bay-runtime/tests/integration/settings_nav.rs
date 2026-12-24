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
fn a_search_finds_single_settings_titles_first() {
    use bay_runtime::settings_nav::{find_settings, settings};
    assert!(settings().len() > 80);
    assert!(
        settings().iter().any(|e| e.pane == "engines"),
        "WebKit's engine settings are searchable"
    );
    assert!(
        find_settings("w", |_| true).is_empty(),
        "one letter finds nothing"
    );
    let found: Vec<&str> = find_settings("warn quit", |_| true)
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(found, ["general.warnBeforeQuitting"]);
    let dark = find_settings("dark", |_| true);
    assert_eq!(dark[0].pane, "appearance", "found by its words");
    assert!(find_settings("calculator", |_| true)[0].title == "Calculator");
    assert_eq!(
        find_settings("icloud passwords", |_| true)[0].id,
        "passwords.icloudPasswords"
    );
    assert_eq!(
        find_settings("icloud passkey", |_| true)[0].id,
        "engines.passkeys"
    );
    let diagnostics = find_settings("crash reports", |_| true);
    assert_eq!(diagnostics[0].id, "privacy.diagnostics");
    assert_eq!(diagnostics[0].title, "Crash reports and usage");
    assert!(find_settings("xyzzy plugh", |_| true).is_empty());
}

#[test]
fn a_setting_its_pane_leaves_out_gives_its_place_to_the_next() {
    use bay_runtime::settings_nav::find_settings;
    let ids = |top: bool| -> Vec<&str> {
        find_settings("sidebar", |e| !(top && e.sidebar_tabs_only))
            .iter()
            .map(|e| e.id.as_str())
            .collect()
    };
    assert!(ids(false).contains(&"appearance.showSidebarOnOption"));
    assert!(!ids(true).contains(&"appearance.showSidebarOnOption"));
    assert!(!ids(true).contains(&"appearance.hideSingleSpaceHeader"));
    assert!(ids(true).contains(&"appearance.sidebarPosition"));
}

#[test]
fn engine_settings_have_a_sidebar_destination_and_searchable_controls() {
    use bay_runtime::settings_nav::find_settings;
    assert_eq!(item_of("engines").title, "Engines");
    let mut nav = Nav::default();
    nav.go("engines", None);
    assert_eq!(nav.pane, "engines");
    assert!(
        find_settings("bring sign-ins", |_| true)
            .iter()
            .any(|e| e.id == "engines.engineSignIns")
    );
}
