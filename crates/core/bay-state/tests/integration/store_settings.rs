//! The settings as the app loads them (store/settings.ts restoreSettings, featureSettings.test.mjs) and the search
//! engine an extension controls (tabs.test.mjs).

use crate::support;

use bay_state::store::Settings;
use serde_json::{Map, Value, json};
use support::browser;

fn restore(saved: Value) -> Settings {
    Settings::restore(serde_json::from_value::<Map<String, Value>>(saved).unwrap())
}

#[test]
fn defaults_fill_what_wasnt_saved_and_older_names_move_to_todays() {
    let s = restore(json!({
        "defaultProfileId": "work",
        "warnBeforeMovingTabsToProfile": false,
        "openLinksInHarbor": true,
        "harborSize": [500, 700],
        "shortcuts": { "newHarbor": "cmd+opt+n", "switchProfile": "ctrl+1" },
    }));
    assert_eq!(s.value("defaultSpaceId"), Some(&json!("work")));
    assert_eq!(s.value("warnBeforeMovingTabsToSpace"), Some(&json!(false)));
    assert_eq!(s.value("openLinksInLittleBay"), Some(&json!(true)));
    assert_eq!(s.value("littleBaySize"), Some(&json!([500, 700])));
    assert_eq!(
        s.0["shortcuts"],
        json!({ "newLittleBay": "cmd+opt+n", "switchSpace": "ctrl+1" })
    );
    assert!(!s.0.contains_key("harborSize"));
    assert_eq!(
        s.0.get("restoreSession"),
        Some(&json!(true)),
        "written out, as the app writes it"
    );
}

#[test]
fn interface_scale_is_local_validated_and_independent_of_density() {
    for (saved, scale) in [("100", 1.), ("110", 1.1), ("125", 1.25), ("500", 1.)] {
        let s = restore(json!({"interfaceScale": saved, "density": "compact"}));
        assert_eq!(s.interface_scale(), scale);
        assert_eq!(s.str("density"), Some("compact"));
    }
    assert_eq!(restore(json!({"interfaceScale": 0})).interface_scale(), 1.);
    assert!(!Settings::descriptor("interfaceScale").unwrap().synced);
}

#[test]
fn sidebar_reading_progress_is_off_unless_enabled() {
    assert!(!Settings::default().show_sidebar_reading_progress());
    assert!(!restore(json!({})).show_sidebar_reading_progress());
    assert!(restore(json!({"showSidebarReadingProgress": true})).show_sidebar_reading_progress());
}

#[test]
fn a_new_window_is_glass_on_a_mac_and_a_saved_material_stays() {
    let material = |saved| restore(saved).str("windowMaterial").map(str::to_owned);
    let default = if cfg!(target_os = "macos") {
        "glass"
    } else {
        "solid"
    };
    assert_eq!(material(json!({})).as_deref(), Some(default));
    let solid = material(json!({"windowMaterial": "solid"}));
    assert_eq!(solid.as_deref(), Some("solid"));
}

#[test]
fn engine_settings_that_cant_be_used_take_the_default_and_site_rules_key_by_domain() {
    let s = restore(json!({
        "engineMode": "gecko",
        "siteEngines": { "https://accounts.netflix.com/login": "webkit", "example.org": "trident" },
    }));
    assert_eq!(s.engine_mode(), "automatic");
    assert_eq!(s.0["siteEngines"], json!({ "netflix.com": "webkit" }));
}

#[test]
fn loaded_values_are_checked_link_rules_density_awake_sites() {
    let s = restore(json!({
        "density": "huge",
        "awakeSites": ["https://Slack.com/", "bad site", "*.example.com", "mail.google.com", "mail.google.com"],
        "externalLinkRules": [
            { "id": "a", "pattern": " github.com ", "destination": { "kind": "newWindow" } },
            { "id": "a", "pattern": "dup.com", "destination": { "kind": "newWindow" } },
            { "id": "b", "pattern": "bad pattern?", "destination": { "kind": "newWindow" } },
            { "id": "c", "pattern": "bad pattern?", "destination": { "kind": "newWindow" } },
            { "id": "c", "pattern": "fine.com", "destination": { "kind": "newWindow" } },
        ],
        "externalLinkDefault": { "kind": "nowhere" },
    }));
    assert_eq!(s.0["density"], json!("comfortable"));
    assert_eq!(s.0["awakeSites"], json!(["slack.com", "mail.google.com"]));
    assert_eq!(
        s.0["externalLinkRules"],
        json!([
            { "id": "a", "pattern": "github.com", "destination": { "kind": "newWindow" } },
            { "id": "c", "pattern": "fine.com", "destination": { "kind": "newWindow" } },
        ])
    );
    assert_eq!(s.0["externalLinkDefault"], Value::Null);
}

#[test]
fn an_extension_that_took_the_default_search_engine_controls_it_until_it_goes() {
    let mut b = browser();
    let ddg = json!({ "profile": "", "extensionId": "dcielhccnenaljfdmekhnepaeenphgjp", "extensionName": "Search Fixture Default", "name": "DuckDuckGo Fixture",
                      "keyword": "ddgfix", "url": "https://duckduckgo.com/?q=%s&t=nnfixture", "isDefault": true });
    let mut wiki = ddg.clone();
    wiki["extensionId"] = json!("lfkochledepkdapbginilfnephdpkfjc");
    wiki["name"] = json!("Wikipedia Fixture");
    wiki["url"] = json!("https://en.wikipedia.org/w/index.php?search=%s");
    wiki["isDefault"] = json!(false);
    b.update_settings([
        ("searchEngine".to_owned(), json!("bing")),
        ("extensionSearchEngines".to_owned(), json!([ddg, wiki])),
    ]);
    assert_eq!(
        b.settings.search_url_prefix(),
        "https://duckduckgo.com/?q=%s&t=nnfixture"
    );
    b.update_settings([("extensionSearchEngines".to_owned(), json!([wiki]))]);
    assert!(b.settings.search_url_prefix().contains("bing.com"));
    b.update_settings([(
        "searchEngine".to_owned(),
        json!("extension:lfkochledepkdapbginilfnephdpkfjc"),
    )]);
    assert_eq!(
        b.settings.search_url_prefix(),
        "https://en.wikipedia.org/w/index.php?search=%s"
    );
    b.update_settings([("extensionSearchEngines".to_owned(), json!([]))]);
    assert!(
        b.settings.search_url_prefix().contains("google.com"),
        "a removed engine falls back to Google"
    );
}

#[test]
fn choosing_a_tab_layout_sets_every_window_and_the_setting() {
    let mut b = browser();
    let one = b.create_window(bay_state::store::CreateWindow::default());
    let two = b.create_window(bay_state::store::CreateWindow::default());
    b.toggle_tab_layout(&one);
    assert_eq!(b.windows[&one].tab_layout.as_deref(), Some("top"));
    b.set_tab_layout("sidebar");
    for w in [&one, &two] {
        assert_eq!(b.windows[w].tab_layout.as_deref(), Some("sidebar"));
    }
    assert_eq!(b.settings.str("tabLayout"), Some("sidebar"));
    b.set_tab_layout("vertical");
    assert_eq!(
        b.settings.str("tabLayout"),
        Some("sidebar"),
        "an unknown layout changes nothing"
    );
}

#[test]
fn custom_search_engines_are_checked_added_changed_and_removed() {
    use bay_state::store::EngineInput;
    let mut b = browser();
    let input = |name: &str, keyword: &str, url: &str| EngineInput {
        name: name.into(),
        keyword: keyword.into(),
        url: url.into(),
    };
    assert_eq!(
        b.add_custom_engine(&input("", "w", "https://w.example/?q=%s"))
            .unwrap_err(),
        "Enter a name."
    );
    assert!(
        b.add_custom_engine(&input("W", "!w", "https://w.example/?q=%s"))
            .unwrap_err()
            .contains("without !")
    );
    assert!(
        b.add_custom_engine(&input("W", "w", "ftp://w.example/%s"))
            .unwrap_err()
            .contains("http://")
    );
    assert!(
        b.add_custom_engine(&input("W", "w", "https://w.example/"))
            .unwrap_err()
            .contains("%s")
    );
    let id = b
        .add_custom_engine(&input(
            " Wiki ",
            "W",
            "https://en.wikipedia.org/w/index.php?search=%s",
        ))
        .unwrap();
    assert!(
        b.add_custom_engine(&input("Other", "w", "https://o.example/?q=%s"))
            .unwrap_err()
            .contains("already used")
    );
    let engines = b.settings.search_engines();
    let wiki = engines.iter().find(|e| e.id == id).unwrap();
    assert_eq!((wiki.name.as_str(), wiki.keyword.as_str()), ("Wiki", "w"));
    b.update_custom_engine(
        &id,
        &input(
            "Wikipedia",
            "w",
            "https://en.wikipedia.org/w/index.php?search=%s",
        ),
    )
    .unwrap();
    b.set_search_engine(&id);
    assert_eq!(b.settings.str("searchEngine"), Some(id.as_str()));
    b.set_search_engine("nope");
    assert_eq!(
        b.settings.str("searchEngine"),
        Some(id.as_str()),
        "an unknown engine isn't chosen"
    );
    b.remove_custom_engine(&id);
    assert!(b.settings.search_engines().iter().all(|e| e.id != id));
    assert_ne!(
        b.settings.str("searchEngine"),
        Some(id.as_str()),
        "the default goes back to the app's"
    );
    assert!(
        b.update_custom_engine(&id, &input("x", "x", "https://x.example/%s"))
            .is_err()
    );
}

#[test]
fn restore_salvages_engine_rules_and_last_valid_domain_wins() {
    let settings = restore(json!({
        "siteEngines": {
            "example.com": "webkit", "broken.com": null, "number.org": 1,
            "object.org": {}, "www.example.com": "chromium", "bad.example.com": false,
            "example.net": "webkit", "bad host": "webkit"
        },
        "futureField": {"nested": [1,2]},
    }));
    assert_eq!(
        settings.0["siteEngines"],
        json!({"example.com":"chromium","example.net":"webkit"})
    );
    assert_eq!(settings.0["futureField"], json!({"nested":[1,2]}));
    assert_eq!(Settings::restore(settings.0.clone()), settings);
}

#[test]
fn managed_settings_have_decodable_defaults_and_explicit_sync_policy() {
    for (key, default) in Settings::defaults() {
        let setting = Settings::descriptor(key).unwrap();
        assert_eq!(setting.decode(default).as_ref(), Some(default), "{key}");
        if default.is_boolean() {
            assert!(setting.decode(&json!("false")).is_none(), "{key}");
        }
    }
    for key in bay_state::store::SYNCED_SETTINGS {
        assert!(Settings::descriptor(key).unwrap().synced);
    }
    for key in ["scrollPictureInPicture", "rightDragNavigation"] {
        let setting = Settings::descriptor(key).unwrap();
        assert_eq!(setting.default, &json!(false));
        assert!(!setting.synced);
    }
    for key in ["translationPairs", "pinShortcuts"] {
        let setting = Settings::descriptor(key).unwrap();
        assert_eq!(setting.default, &json!({}));
        assert!(!setting.synced);
    }
    let hours = Settings::descriptor("cleanUpInactiveTabsAfterHours").unwrap();
    assert_eq!(hours.decode(&Value::Null), Some(Value::Null));
    assert_eq!(hours.decode(&json!(0.5)), Some(json!(0.5)));
    for bad in [json!(-1), json!(0), json!("6"), json!(false)] {
        assert!(hours.decode(&bad).is_none());
    }
}
