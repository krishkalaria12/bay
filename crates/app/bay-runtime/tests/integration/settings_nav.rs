//! The settings window's sections and pages, its search, and Back and Forward.

use bay_runtime::settings_nav::{Found, Nav, Need, PAGES, Page, SECTIONS, Setting, find, moved};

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
fn every_former_pane_leads_somewhere_that_took_it_in() {
    let now = [
        ("general", "general"),
        ("search", "search"),
        ("appearance", "appearance"),
        ("tabs", "tabs"),
        ("sync", "spaces"),
        ("shortcuts", "shortcuts"),
        ("spaces", "spaces"),
        ("liveFolders", "liveFolders"),
        ("links", "links"),
        ("engines", "advanced"),
        ("widevine", "advanced"),
        ("passwords", "passwords"),
        ("autofill", "autofill"),
        ("privacy", "privacy"),
        ("extensions", "extensions"),
        ("plugins", "plugins"),
        ("calendar", "calendar"),
        ("advanced", "advanced"),
    ];
    for (former, page) in now {
        assert_eq!(Page::of(former).id, page);
        if let Some(setting) = moved(former) {
            assert_eq!(setting.page().id, page, "{former}");
        }
    }
    assert_eq!(moved("sync"), Some(Setting::SyncFolder));
    assert_eq!(moved("engines"), Some(Setting::EngineMode));
    assert_eq!(moved("widevine"), Some(Setting::Widevine));
    assert_eq!(first("widevine"), Found::Setting(Setting::Widevine));
}

#[test]
fn every_page_opens_from_a_section_under_its_own_name() {
    let mut ids = std::collections::HashSet::new();
    let mut titles = std::collections::HashSet::new();
    for page in Page::all() {
        assert!(ids.insert(page.id), "{} is there twice", page.id);
        assert!(titles.insert(page.title), "{} is there twice", page.title);
    }
    assert!(SECTIONS.iter().all(|section| section.is_section()));
    for page in PAGES {
        assert!(!page.is_section());
        assert!(page.section().is_section(), "{}", page.id);
        assert_eq!(page.under(), Some(page.section().title));
    }
}

#[test]
fn every_setting_is_on_a_page_and_has_its_own_id() {
    let mut ids = std::collections::HashSet::new();
    for &setting in Setting::ALL {
        let id = setting.id();
        assert!(ids.insert(id), "{id} is there twice");
        assert_eq!(Setting::from_id(id), Some(setting));
        assert!(id.starts_with(&format!("{}.", setting.page().id)), "{id}");
        assert!(!setting.title().ends_with(':'), "{id}");
        assert_ne!(setting.title(), setting.page().title, "{id}");
    }
    assert_eq!(Setting::from_id("general.nowhere"), None);
}

#[test]
fn a_search_leads_to_what_it_names_before_what_is_about_it() {
    assert!(found("").is_empty());
    assert_eq!(first("downloads"), Found::Setting(Setting::TidyDownloads));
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
    // A page's own name leads to it, before the settings that share a word with it or are only about it.
    for page in Page::all() {
        assert_eq!(first(page.title), Found::Page(page));
    }
    // Part of a name leads to a setting first.
    assert!(matches!(first("tab"), Found::Setting(_)));
    assert!(found("cookies").contains(&Found::Page(Page::of("privacy"))));
    assert!(found("xyzzy plugh").is_empty());
}

#[test]
fn a_search_for_a_former_pane_finds_what_took_it_in() {
    for (former, page) in [
        ("tabs", "tabs"),
        ("links", "links"),
        ("sync", "spaces"),
        ("shortcuts", "shortcuts"),
        ("engines", "advanced"),
        ("autofill", "autofill"),
        ("live folders", "liveFolders"),
        ("site permissions", "sitePermissions"),
        ("previews", "previews"),
    ] {
        let page = Found::Page(Page::of(page));
        assert!(found(former).contains(&page), "{former}");
    }
}

#[test]
fn a_short_search_stays_short() {
    assert!(found("e").iter().all(|f| matches!(f, Found::Page(_))));
    for query in ["a", "to", "se", "open"] {
        assert!(found(query).len() <= 9, "{query}");
    }
}

#[test]
fn what_is_not_offered_gives_its_place_to_the_next() {
    let clean_up = Found::Page(Page::of("cleanUp"));
    assert_eq!(first("clean up"), clean_up);
    let without = find("clean up", |found| found != clean_up);
    assert!(!without.is_empty() && !without.contains(&clean_up));
}

#[test]
fn what_is_found_says_what_it_needs_until_it_has_it() {
    let settings = |layout: &str| {
        let mut settings = bay_state::store::Settings::default();
        settings.set("tabLayout", layout);
        settings
    };
    let hide = Found::Setting(Setting::HideSingleSpaceHeader);
    assert_eq!(hide.unmet(&settings("sidebar"), false), None);
    let need = hide.unmet(&settings("top"), false).expect("tabs on top");
    assert_eq!(need, Need::SidebarTabs);
    assert_eq!(need.decided_by(), Setting::TabLayout);
    let progress = Found::Setting(Setting::ShowSidebarReadingProgress);
    assert_eq!(first("blue line"), progress);
    assert_eq!(progress.unmet(&settings("sidebar"), false), None);
    assert_eq!(
        progress.unmet(&settings("top"), false),
        Some(Need::SidebarTabs)
    );
    let side = Found::Setting(Setting::SidebarPosition);
    assert_eq!(side.unmet(&settings("top"), false), None);

    let tuck = Found::Setting(Setting::HideToolbarWhileScrolling);
    assert_eq!(tuck.unmet(&settings("sidebar"), false), Some(Need::TopTabs));
    assert_eq!(tuck.unmet(&settings("top"), false), None);

    let devices = Found::Page(Page::of("syncDevices"));
    assert_eq!(devices.unmet(&settings("sidebar"), false), Some(Need::Sync));
    assert_eq!(devices.unmet(&settings("sidebar"), true), None);
}

#[test]
fn what_decides_a_need_needs_nothing_itself() {
    for need in Setting::ALL.iter().filter_map(|setting| setting.need()) {
        assert_eq!(need.decided_by().need(), None, "{need:?}");
    }
}
