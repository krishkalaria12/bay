//! The settings window's panes and Back and Forward (components/settings/SettingsWindow.tsx, windows.ts).

use bay_runtime::settings_nav::{Found, Nav, Need, Setting, find, item_of};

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

fn found(query: &str) -> Vec<Found> {
    find(query, |_| true)
}

fn first(query: &str) -> Found {
    found(query)[0]
}

#[test]
fn every_setting_is_in_a_pane_and_has_its_own_id() {
    let mut ids = std::collections::HashSet::new();
    for &setting in Setting::ALL {
        assert!(ids.insert(setting.id()), "{} is there twice", setting.id());
        assert_eq!(Setting::from_id(setting.id()), Some(setting));
        assert_eq!(
            item_of(setting.pane()).id,
            setting.pane(),
            "{}",
            setting.id()
        );
        assert!(!setting.title().ends_with(':'), "{}", setting.id());
    }
    assert_eq!(Setting::from_id("general.nowhere"), None);
}

#[test]
fn a_search_leads_to_what_it_names_before_what_is_about_it() {
    assert!(found("").is_empty());
    assert_eq!(first("downloads"), Found::Setting(Setting::Downloads));
    assert_eq!(
        found("downloads")[1],
        Found::Setting(Setting::TidyDownloads)
    );
    assert_eq!(
        first("warn quit"),
        Found::Setting(Setting::WarnBeforeQuitting)
    );
    assert_eq!(first("dark"), Found::Setting(Setting::AdaptiveDarkMode));
    assert_eq!(first("icloud passkey"), Found::Setting(Setting::Passkeys));
    assert_eq!(first("crash reports"), Found::Setting(Setting::Diagnostics));
    assert_eq!(
        first("bring sign-ins"),
        Found::Setting(Setting::EngineSignIns)
    );
    // A pane's own name leads to it, before the settings that share a word with it or are only about it.
    assert_eq!(first("tabs"), Found::Pane(item_of("tabs")));
    assert_eq!(first("extensions"), Found::Pane(item_of("extensions")));
    // Part of a name leads to a setting first.
    assert!(matches!(first("tab"), Found::Setting(_)));
    assert!(found("tab").contains(&Found::Pane(item_of("tabs"))));
    assert!(found("cookies").contains(&Found::Pane(item_of("privacy"))));
    assert!(found("xyzzy plugh").is_empty());
}

#[test]
fn a_short_search_stays_short() {
    assert!(found("e").iter().all(|f| matches!(f, Found::Pane(_))));
    for query in ["a", "to", "se", "open"] {
        assert!(found(query).len() <= 9, "{query}");
    }
}

#[test]
fn what_is_not_offered_gives_its_place_to_the_next() {
    let without = find("downloads", |f| f != Found::Setting(Setting::Downloads));
    assert_eq!(without[0], Found::Setting(Setting::TidyDownloads));
}

#[test]
fn a_setting_says_what_it_needs_until_it_has_it() {
    let hide = Setting::HideSingleSpaceHeader;
    let settings = |layout: &str| {
        let mut settings = bay_state::store::Settings::default();
        settings.set("tabLayout", layout);
        settings
    };
    assert_eq!(hide.unmet(&settings("sidebar"), false), None);
    let need = hide.unmet(&settings("top"), false).expect("tabs on top");
    assert_eq!(need, Need::SidebarTabs);
    assert_eq!(need.decided_by(), Setting::TabLayout);
    assert_eq!(
        Setting::SidebarPosition.unmet(&settings("top"), false),
        None
    );

    let tuck = Setting::HideToolbarWhileScrolling;
    assert_eq!(tuck.unmet(&settings("sidebar"), false), Some(Need::TopTabs));
    assert_eq!(tuck.unmet(&settings("top"), false), None);

    let devices = Setting::SyncDevices;
    assert_eq!(devices.unmet(&settings("sidebar"), false), Some(Need::Sync));
    assert_eq!(devices.unmet(&settings("sidebar"), true), None);
}

#[test]
fn what_decides_a_need_needs_nothing_itself() {
    for need in Setting::ALL.iter().filter_map(|setting| setting.need()) {
        assert_eq!(need.decided_by().need(), None, "{need:?}");
    }
}
