//! apps/browser/src/store/engines.test.mjs: which engine a tab's page runs in, Chromium or WebKit.

mod support;

use bay_state::Browser;
use bay_state::model::{EnginePick, Tab};
use bay_state::store::{
    CreateWindow, EngineSwitch, NewTab, protected_video_site, registrable_domain, site_domain_of,
    site_from_input, site_of,
};
use serde_json::{Value, json};
use support::browser;

struct Setup {
    b: Browser,
    w: String,
}

fn setup(settings: Value) -> Setup {
    let mut b = browser();
    b.set_webkit_on(true);
    let w = b.create_window(CreateWindow::default());
    for (key, value) in settings.as_object().unwrap() {
        b.settings.0.insert(key.clone(), value.clone());
    }
    Setup { b, w }
}

impl Setup {
    /// A tab as the React tests make one: an address, no navigation, and what `patch` sets.
    fn tab(&mut self, url: &str, patch: impl FnOnce(&mut Tab)) -> String {
        let id = self.b.new_tab(&self.w, NewTab::default()).unwrap();
        let t = self.b.tabs.get_mut(&id).unwrap();
        t.url = url.to_owned();
        t.navigation = None;
        t.opener_id = None;
        t.engine = None;
        patch(t);
        id
    }
}

fn engine(name: &str) -> impl FnOnce(&mut Tab) + use<> {
    let name = name.to_owned();
    move |t| t.engine = Some(name)
}

fn adopt(id: &str) -> impl FnOnce(&mut Tab) + use<> {
    let id = id.to_owned();
    move |t| t.adopt_id = Some(id)
}

#[test]
fn a_site_is_its_scheme_host_and_port_and_nothing_else() {
    let site = |url| site_of(url);
    assert_eq!(
        site("https://www.Netflix.com/watch/1?x=2#y").as_deref(),
        Some("https://www.netflix.com")
    );
    assert_eq!(
        site("http://localhost:8080/a").as_deref(),
        Some("http://localhost:8080")
    );
    assert_eq!(
        site("https://example.com:443/").as_deref(),
        Some("https://example.com")
    );
    assert_eq!(site("bay://settings"), None);
    assert_eq!(site("not a url"), None);
}

#[test]
fn a_tab_keeps_its_engine_else_follows_its_adoption_its_opener_then_its_site() {
    let mut s = setup(json!({}));
    let fixed = s.tab("https://www.netflix.com/", engine("chromium"));
    let popup = s.tab("", adopt("webkit:3"));
    let chrome = s.tab("https://www.netflix.com/", adopt("nncore:9"));
    let opener = s.tab("https://www.netflix.com/", engine("webkit"));
    let from = opener.clone();
    let link = s.tab("https://example.com/", |t| t.opener_id = Some(from));
    let typed = s.tab("https://www.netflix.com/", |_| {});
    let copy = s.tab("", adopt(&format!("clone:{opener}")));
    let is = |id: &str| s.b.tab_engine(id);
    assert_eq!(is(&fixed), "chromium");
    assert_eq!(is(&popup), "webkit");
    assert_eq!(is(&chrome), "chromium");
    assert_eq!(is(&link), "webkit");
    assert_eq!(is(&typed), "webkit");
    assert_eq!(is(&copy), "webkit");
    assert_eq!(is("gone"), "chromium");
}

#[test]
fn streaming_sites_open_in_webkit_over_https_subdomains_included() {
    for (url, protected) in [
        ("https://www.netflix.com/watch/1", true),
        ("https://netflix.com/", true),
        ("https://open.spotify.com/track/1", true),
        ("https://www.spotify.com/", false),
        ("https://netflix.com.example.com/", false),
        ("https://notnetflix.com/", false),
        ("http://www.netflix.com/", false),
    ] {
        assert_eq!(protected_video_site(url), protected, "{url}");
    }
    let s = setup(json!({}));
    assert_eq!(s.b.chosen_engine("https://example.com/"), None);
    assert_eq!(
        s.b.chosen_engine("https://www.netflix.com/").as_deref(),
        Some("webkit")
    );
    assert_eq!(s.b.engine_for_url("https://example.com/"), "chromium");
    assert_eq!(
        s.b.engine_for_url("https://www.netflix.com/browse"),
        "webkit"
    );
}

#[test]
fn chromiums_own_pages_always_open_in_chromium() {
    let mut s = setup(json!({}));
    let version = s.tab("bay://version", engine("webkit"));
    assert_eq!(s.b.tab_engine(&version), "chromium");
    assert_eq!(s.b.engine_for_url("bay://extensions"), "chromium");
    assert_eq!(
        s.b.engine_for_url("chrome-extension://abc/options.html"),
        "chromium"
    );
}

#[test]
fn the_mark_shows_on_a_web_page_away_from_the_engine_others_open_in() {
    let marks = |settings: Value| {
        let mut s = setup(settings);
        let w = s.tab("https://a.com/", engine("webkit"));
        let c = s.tab("https://a.com/", engine("chromium"));
        let n = s.tab("bay://history", engine("webkit"));
        [w, c, n].map(|id| s.b.engine_mark(&id))
    };
    let webkit = || Some("webkit".to_owned());
    let chromium = || Some("chromium".to_owned());
    assert_eq!(marks(json!({})), [webkit(), None, None]);
    assert_eq!(
        marks(json!({ "defaultEngine": "webkit" })),
        [None, chromium(), None]
    );
    assert_eq!(
        marks(json!({ "engineMode": "webkit" })),
        [None, chromium(), None]
    );
    assert_eq!(
        marks(json!({ "engineMode": "chromium" })),
        [webkit(), None, None]
    );
}

#[test]
fn without_webkit_every_page_stays_in_chromium_whatever_the_synced_settings_say() {
    let mut s = setup(
        json!({ "engineMode": "webkit", "defaultEngine": "webkit", "siteEngines": { "example.com": "webkit" } }),
    );
    let a = s.tab("https://www.netflix.com/", engine("webkit"));
    let b = s.tab("https://example.com/", adopt("webkit:3"));
    let c = s.tab("https://example.com/", |_| {});
    s.b.set_webkit_on(false);
    for id in [&a, &b, &c] {
        assert_eq!(s.b.tab_engine(id), "chromium");
        assert_eq!(s.b.wanted_engine(id), "chromium");
        assert_eq!(s.b.engine_mark(id), None);
        assert_eq!(s.b.engine_switch_for(id), None);
    }
    assert_eq!(s.b.chosen_engine("https://www.netflix.com/"), None);
    let t = s.b.tabs[&c].clone();
    assert_eq!(
        s.b.typed_navigation_engine(&t, "https://example.com/"),
        "chromium"
    );
}

#[test]
fn site_rules_key_by_registrable_domain_subdomains_included() {
    for (url, domain) in [
        ("https://accounts.figma.com/login", "figma.com"),
        ("https://www.bbc.co.uk/news", "bbc.co.uk"),
        ("https://me.github.io/x", "me.github.io"),
        ("http://localhost:3000/", "localhost"),
        ("http://192.168.1.4/", "192.168.1.4"),
    ] {
        assert_eq!(site_domain_of(url).as_deref(), Some(domain));
    }
    assert_eq!(
        registrable_domain("Accounts.Example.co.uk."),
        "example.co.uk"
    );
    let s = setup(json!({ "siteEngines": { "figma.com": "webkit" } }));
    assert_eq!(s.b.engine_for_url("https://www.figma.com/file/1"), "webkit");
    assert_eq!(
        s.b.engine_for_url("https://figma.community.example/"),
        "chromium"
    );
}

#[test]
fn a_typed_rule_site_is_reduced_to_its_domain() {
    let site = |text| site_from_input(text);
    assert_eq!(site(" Figma.com ").as_deref(), Some("figma.com"));
    assert_eq!(
        site("https://accounts.figma.com/login?x=1").as_deref(),
        Some("figma.com")
    );
    assert_eq!(site("www.bbc.co.uk").as_deref(), Some("bbc.co.uk"));
    assert_eq!(site("localhost:3000").as_deref(), Some("localhost"));
    for bad in ["", "  ", "not a site", "..", ".com.", "a..b", "https://"] {
        assert_eq!(site(bad), None, "{bad:?}");
    }
}

#[test]
fn the_order_is_chromium_only_the_mode_the_pick_the_rule_streaming_the_default() {
    let wanted = |settings: Value| {
        let mut s = setup(settings);
        let pick = EnginePick {
            engine: "webkit".into(),
            site: "github.com".into(),
            extra: Default::default(),
        };
        let tabs = [
            s.tab("bay://settings", |_| {}),
            s.tab("https://github.com/", |t| {
                t.engine = Some("webkit".into());
                t.engine_pick = Some(pick);
            }),
            s.tab("https://www.figma.com/", |_| {}),
            s.tab("https://www.netflix.com/", |_| {}),
            s.tab("https://example.com/", |_| {}),
            s.tab("https://example.com/", adopt("nncore:4")),
        ];
        tabs.map(|id| s.b.wanted_engine(&id))
            .map(|e| e.chars().next().unwrap())
            .iter()
            .collect::<String>()
    };
    // settings, picked, ruled, streaming, plain, an extension's: c(hromium) or w(ebkit).
    assert_eq!(
        wanted(json!({ "siteEngines": { "figma.com": "webkit", "github.com": "chromium" } })),
        "cwwwcc"
    );
    assert_eq!(
        wanted(json!({ "streamingInWebKit": false, "defaultEngine": "webkit" })),
        "cwwwww"
    );
    assert_eq!(wanted(json!({ "streamingInWebKit": false })), "cwcccc");
    assert_eq!(
        wanted(json!({ "siteEngines": { "netflix.com": "chromium" } })),
        "cwcccc"
    );
    assert_eq!(
        wanted(json!({ "engineMode": "chromium", "siteEngines": { "figma.com": "webkit" } })),
        "cccccc"
    );
    assert_eq!(
        wanted(json!({ "engineMode": "webkit", "siteEngines": { "github.com": "chromium" } })),
        "cwwwwc"
    );
}

#[test]
fn a_typed_address_follows_its_sites_rule_or_the_default_and_a_pick_holds_on_its_site() {
    let typed = |settings: Value, url: &str| {
        let mut s = setup(settings);
        let id = s.tab("https://github.com/", |t| {
            t.engine = Some("webkit".into());
            t.engine_pick = Some(EnginePick {
                engine: "webkit".into(),
                site: "github.com".into(),
                extra: Default::default(),
            });
        });
        let t = s.b.tabs[&id].clone();
        s.b.typed_navigation_engine(&t, url)
    };
    assert_eq!(typed(json!({}), "https://gist.github.com/x"), "webkit");
    assert_eq!(typed(json!({}), "https://example.com/"), "chromium");
    assert_eq!(
        typed(json!({ "defaultEngine": "webkit" }), "https://example.com/"),
        "webkit"
    );
    assert_eq!(typed(json!({}), "bay://settings"), "chromium");
    assert_eq!(
        typed(
            json!({ "engineMode": "chromium" }),
            "https://www.netflix.com/x"
        ),
        "chromium"
    );
}

#[test]
fn a_fresh_links_tab_takes_its_openers_engine_unless_the_mode_decides() {
    for (mode, engine_of_link) in [("automatic", "webkit"), ("chromium", "chromium")] {
        let mut s = setup(json!({ "engineMode": mode }));
        let opener = s.tab("https://www.netflix.com/", engine("webkit"));
        let link = s.tab("https://example.com/", |t| t.opener_id = Some(opener));
        assert_eq!(s.b.tab_engine(&link), engine_of_link);
    }
}

#[test]
fn a_tab_offers_the_other_engine_and_its_sites_rule_only_in_automatic_mode() {
    let mut s = setup(json!({ "siteEngines": { "figma.com": "webkit" } }));
    let w = s.tab("https://www.figma.com/file/1", engine("webkit"));
    let settings = s.tab("bay://settings", |_| {});
    assert_eq!(
        s.b.engine_switch_for(&w),
        Some(EngineSwitch {
            engine: "webkit".into(),
            other: "chromium".into(),
            site: "figma.com".into(),
            rule: Some("webkit".into()),
        })
    );
    assert_eq!(s.b.engine_switch_for(&settings), None);
    s.b.settings
        .0
        .insert("engineMode".into(), json!("chromium"));
    assert_eq!(s.b.engine_switch_for(&w), None);
}

#[test]
fn a_move_reloads_the_page_in_the_other_engine_and_a_pick_stays_while_it_says_something() {
    let mut s = setup(json!({}));
    let id = s.tab("https://example.com/", adopt("nncore:2"));
    s.b.move_to_engine(&id, "webkit", "https://example.com/");
    let t = &s.b.tabs[&id];
    assert_eq!((t.engine.as_deref(), &t.adopt_id), (Some("webkit"), &None));
    assert_eq!(
        t.navigation
            .as_ref()
            .map(|n| (n.url.as_str(), n.user_initiated)),
        Some(("https://example.com/", true))
    );
    s.b.keep_engine_pick(&id, "webkit", "example.com");
    assert!(s.b.tabs[&id].engine_pick.is_some());
    s.b.keep_engine_pick(&id, "chromium", "example.com");
    assert_eq!(
        s.b.tabs[&id].engine_pick, None,
        "the default engine already is that"
    );
    // A sleeping tab only takes the engine.
    let asleep = s.tab("https://b.com/", |t| {
        t.wake_adopt_id = Some("restore:1".into())
    });
    s.b.move_to_engine(&asleep, "webkit", "https://b.com/");
    assert_eq!(s.b.tabs[&asleep].navigation, None);
    s.b.take_engine(&asleep, "webkit");
    assert_eq!(s.b.tabs[&asleep].wake_adopt_id, None);
}

#[test]
fn an_edited_rule_replaces_the_one_it_was() {
    let mut s = setup(json!({ "siteEngines": { "figma.com": "webkit" } }));
    s.b.set_site_rule("example.com", Some("webkit"), Some("figma.com"));
    assert_eq!(
        s.b.settings.0["siteEngines"],
        json!({ "example.com": "webkit" })
    );
    s.b.set_site_rule("example.com", None, None);
    assert_eq!(s.b.settings.0["siteEngines"], json!({}));
}
