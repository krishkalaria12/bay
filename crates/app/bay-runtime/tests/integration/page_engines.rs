//! Pages moving between Chromium and WebKit (lib/pageEngines.ts), with the ported tests of the visits WebKit's pages
//! leave (store/engines.test.mjs) and the sign-ins that go along (lib/engineSiteData.test.mjs).

use std::collections::{BTreeSet, HashSet};

use bay_engine_api::calls::SiteSettings;
use bay_runtime::page_engines::sign_ins::{
    Ledger, MAX_CARRIED, PageStorage, SiteCookie, applied, carried, cookies_from,
    cookies_may_carry, plan_carry, storage_from, write_storage_script,
};
use bay_runtime::page_engines::visits::{Visit, Visits, WebKitPage};
use bay_runtime::page_engines::{
    OfferAnswer, Opening, PageEngines, ProtectedVideo, carry_of, opening,
};
use bay_runtime::{PageOp, Pages};
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, resolve_typed};
use serde_json::{Value, json};

// MARK: Visits

fn page<'a>(url: &'a str, title: &'a str, is_loading: bool) -> WebKitPage<'a> {
    WebKitPage {
        url,
        title,
        is_loading,
        committed_url: url,
    }
}

fn visit(profile: &str, url: &str, title: &str, at: f64) -> Visit {
    Visit {
        profile: profile.into(),
        url: url.into(),
        title: title.into(),
        at,
    }
}

#[test]
fn a_webkit_visit_is_recorded_for_the_committed_page_with_its_own_title() {
    let mut v = Visits::default();
    let pending = WebKitPage {
        committed_url: "https://a.com/",
        ..page("https://b.com/", "A's title", true)
    };
    v.note("t", Some(""), pending, 0.);
    v.note("t", Some(""), page("https://b.com/", "A's title", true), 1.);
    v.note("t", Some(""), page("https://b.com/", "", true), 1.);
    assert_eq!(v.take(1.), []);
    v.note("t", Some(""), page("https://b.com/", "B's title", true), 2.);
    v.note("t", Some(""), page("https://b.com/", "B again", false), 2.);
    assert!(
        v.next_due().is_some_and(|due| due <= 2.),
        "the app's tick must drain the completed visit"
    );
    assert_eq!(v.take(2.), [visit("", "https://b.com/", "B's title", 1.)]);
    assert_eq!(v.next_due(), None);
}

#[test]
fn a_page_whose_title_never_changes_is_recorded_once_it_settles() {
    let mut v = Visits::default();
    v.note("t", Some("work"), page("https://b.com/", "Same", false), 0.);
    v.note("t", Some("home"), page("https://b.com/", "Same", false), 0.);
    assert_eq!(v.take(1499.), []);
    assert_eq!(v.next_due(), Some(1500.));
    assert_eq!(v.take(1500.), [visit("work", "https://b.com/", "Same", 0.)]);
}

#[test]
fn a_download_or_an_error_page_is_never_recorded() {
    let mut v = Visits::default();
    for committed_url in ["", "https://a.com/"] {
        let file = WebKitPage {
            committed_url,
            ..page("https://f.com/file.zip", "x", false)
        };
        v.note("t", Some(""), file, 0.);
    }
    assert_eq!(v.take(5000.), []);
}

#[test]
fn one_visits_settling_never_records_the_next() {
    let mut v = Visits::default();
    v.note("t", Some(""), page("https://a.com/", "A", false), 0.);
    v.note("t", Some(""), page("https://b.com/", "A", true), 1400.);
    assert_eq!(v.take(1500.), [visit("", "https://a.com/", "A", 0.)]);
    v.note("t", Some(""), page("https://b.com/", "B", false), 2500.);
    assert_eq!(v.take(2500.), [visit("", "https://b.com/", "B", 1400.)]);
}

#[test]
fn private_visits_and_reloads_arent_written_and_a_closed_tab_is_forgotten() {
    let mut v = Visits::default();
    v.note("p", None, page("https://a.com/", "A", false), 0.);
    v.note("t", Some(""), page("https://a.com/", "A", false), 0.);
    assert_eq!(v.take(1500.).len(), 1);
    v.note("t", Some(""), page("https://a.com/", "A", true), 2000.);
    v.note("t", Some(""), page("https://a.com/", "A", false), 2000.);
    assert_eq!(v.take(9000.), []);
    v.note("t", Some(""), page("https://b.com/", "Old", true), 9000.);
    v.close("t");
    v.close("p");
    assert!(v.next_due().is_some_and(|due| due <= 9000.));
    assert_eq!(v.take(9000.), [visit("", "https://b.com/", "Old", 9000.)]);
    assert!(v.tabs().is_empty());
}

// MARK: Sign-ins

fn cookie(name: &str, value: &str) -> SiteCookie {
    serde_json::from_value(json!({
        "name": name, "value": value, "domain": ".example.com", "path": "/", "secure": true, "httpOnly": true,
        "sameSite": "lax", "priority": "medium",
    }))
    .unwrap()
}

fn keys(cookies: &[SiteCookie]) -> BTreeSet<String> {
    cookies.iter().map(SiteCookie::key).collect()
}

fn names(cookies: &[SiteCookie]) -> Vec<String> {
    cookies
        .iter()
        .map(|c| format!("{}={}", c.name, c.value))
        .collect()
}

#[test]
fn a_first_carry_copies_the_leaving_engines_cookies_and_removes_nothing() {
    let source = [cookie("sid", "a"), cookie("pref", "1")];
    let plan = plan_carry(&source, &[cookie("theme", "dark")], &BTreeSet::new());
    assert_eq!(names(&plan.set), ["sid=a", "pref=1"]);
    assert!(plan.remove.is_empty());
}

#[test]
fn the_leaving_engines_values_win_and_unchanged_cookies_arent_written() {
    let plan = plan_carry(
        &[cookie("sid", "new"), cookie("pref", "1")],
        &[cookie("sid", "old"), cookie("pref", "1")],
        &BTreeSet::new(),
    );
    assert_eq!(names(&plan.set), ["sid=new"]);
}

#[test]
fn a_sign_out_signs_the_other_engine_out_but_its_own_cookies_stay() {
    let known = keys(&[cookie("sid", ""), cookie("pref", "")]);
    let plan = plan_carry(
        &[cookie("pref", "1")],
        &[
            cookie("sid", "a"),
            cookie("pref", "1"),
            cookie("theme", "dark"),
        ],
        &known,
    );
    assert_eq!(
        json!(plan.remove),
        json!([{ "name": "sid", "domain": ".example.com", "path": "/" }])
    );
    assert!(plan.set.is_empty());
}

#[test]
fn a_cookie_is_its_name_domain_and_path_and_keeps_what_the_engine_said_of_it() {
    let mut shouted = cookie("a", "1");
    shouted.domain = ".Example.com".into();
    assert_eq!(shouted.key(), cookie("a", "2").key());
    let mut elsewhere = cookie("a", "1");
    elsewhere.path = "/x".into();
    assert_ne!(elsewhere.key(), cookie("a", "1").key());
    assert_eq!(json!(cookie("a", "1"))["priority"], "medium");
    assert_eq!(json!(cookie("a", "1"))["httpOnly"], true);
    assert_eq!(cookies_from(Value::Null), None);
    assert_eq!(cookies_from(json!([])), Some(vec![]));
    assert!(applied(&json!({ "set": 1, "rejected": 0, "removed": 0 })));
    assert!(!applied(&json!({ "error": "private profile" })));
}

#[test]
fn the_ledger_outlives_the_app_and_keeps_the_sites_carried_last() {
    let mut ledger = Ledger::default();
    ledger.remember("", "a.example", keys(&[cookie("session", "secret")]));
    let document = ledger.document();
    assert!(document.contains("session|.example.com|/"));
    assert!(!document.contains("secret"), "no cookie values are kept");
    let mut again = Ledger::read(Some(&document));
    assert_eq!(again.known("", "a.example").len(), 1);
    assert!(again.known("work", "a.example").is_empty());
    for i in 0..500 {
        again.remember("", &format!("s{i}.example"), BTreeSet::new());
    }
    assert!(again.known("", "a.example").is_empty(), "the oldest went");
    assert_eq!(Ledger::read(Some("not json")).document(), "{}");
}

#[test]
fn storage_carries_as_entries() {
    let storage = storage_from(Some(
        r#"{"local":[["a","1"],["b","</script>"]],"session":[["tab","3"]]}"#,
    ))
    .unwrap();
    assert_eq!(storage.local.len(), 2);
    let script = write_storage_script(&storage);
    assert!(script.contains(r#"put(localStorage, [["a","1"],["b","</script>"]])"#));
    assert!(script.contains(r#"put(sessionStorage, [["tab","3"]])"#));
    for bad in [Some(r#"[["a","1"]]"#), Some("null"), Some("not json"), None] {
        assert_eq!(storage_from(bad), None);
    }
}

// MARK: Moves

struct Setup {
    b: Browser,
    w: String,
}

fn setup(settings: Value) -> Setup {
    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    b.set_webkit_on(true);
    for (key, value) in settings.as_object().unwrap() {
        b.settings.0.insert(key.clone(), value.clone());
    }
    let w = b.create_window(CreateWindow {
        url: Some("https://example.com/".into()),
        ..Default::default()
    });
    Setup { b, w }
}

impl Setup {
    fn first(&self) -> String {
        self.b.active_tab_id(&self.w, None).unwrap()
    }

    fn open(&mut self, url: &str, engine: &str) -> String {
        let id = self
            .b
            .new_tab(
                &self.w,
                NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        self.b.keep_engine(&id, engine);
        id
    }

    fn set(&mut self, key: &str, value: Value) {
        self.b.update_settings([(key.to_owned(), value)]);
    }
}

fn set(ids: &[&String]) -> HashSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

#[test]
fn a_move_is_another_view_and_hands_nothing_off() {
    let mut s = setup(json!({}));
    let id = s.first();
    let mut pages = Pages::default();
    let ready = |_: &str| true;
    let ops = pages.plan(&s.b, false, &ready);
    let PageOp::Create(spec) = &ops[0] else {
        panic!("{ops:?}")
    };
    assert_eq!(spec.engine, "chromium");
    s.b.keep_engine(&id, &spec.engine);
    assert_eq!(
        opening(&s.b, &id, "webkit"),
        Opening::From("https://example.com/".into())
    );
    s.b.move_to_engine(&id, "webkit", "https://example.com/");
    assert_eq!(opening(&s.b, &id, "webkit"), Opening::There);
    let ops = pages.plan(&s.b, false, &ready);
    assert!(
        matches!(
            &ops[0],
            PageOp::Remove {
                hand_off: false,
                ..
            }
        ),
        "{ops:?}"
    );
    assert!(
        matches!(&ops[1], PageOp::Create(spec) if spec.engine == "webkit" && spec.url.as_deref() == Some("https://example.com/")),
        "{ops:?}"
    );
}

#[test]
fn a_settings_change_moves_shown_pages_now_sleeping_ones_at_once_and_the_rest_when_shown() {
    let mut s = setup(json!({}));
    let shown = s.first();
    s.b.keep_engine(&shown, "chromium");
    let awake = s.open("https://awake.com/", "chromium");
    let asleep = s.open("https://asleep.com/", "chromium");
    let picked = s.open("https://picked.com/", "webkit");
    let mut moves = PageEngines::default();
    assert!(!moves.start(&mut s.b, None));
    let is_awake = |id: &str| id != asleep;
    let quiet = moves.follow(&mut s.b, &is_awake, set(&[&shown]));
    assert_eq!(quiet, Default::default());

    s.set("defaultEngine", json!("webkit"));
    let f = moves.follow(&mut s.b, &is_awake, set(&[&shown]));
    assert_eq!(f.moves, [(shown.clone(), "webkit".to_owned())]);
    assert!(f.save && f.changed && f.shown.is_empty());
    assert_eq!(s.b.tab_engine(&asleep), "webkit");
    assert_eq!(s.b.tab_engine(&awake), "chromium", "it moves when shown");
    assert_eq!(s.b.tab_engine(&picked), "webkit");
    assert_eq!(
        serde_json::from_str::<Value>(&moves.moves_document()).unwrap(),
        json!({ awake.clone(): "webkit" })
    );
    let sites: Vec<&str> = f.carries.iter().map(|c| c.site.as_str()).collect();
    assert_eq!(sites, ["asleep.com"]);

    let f = moves.follow(&mut s.b, &is_awake, set(&[&awake]));
    assert_eq!(f.shown, [(awake.clone(), "webkit".to_owned())]);
    assert_eq!(moves.moves_document(), "{}");

    // Bay quit before the tab was shown: it takes its engine at the next launch.
    let mut relaunched = PageEngines::default();
    let document = json!({ awake.clone(): "webkit", "gone": "webkit" }).to_string();
    assert!(relaunched.start(&mut s.b, Some(&document)));
    assert_eq!(s.b.tab_engine(&awake), "webkit");
}

#[test]
fn webkit_switched_off_reopens_its_pages_in_chromium() {
    let mut s = setup(json!({}));
    let id = s.open("https://www.netflix.com/", "webkit");
    let mut moves = PageEngines::default();
    moves.start(&mut s.b, None);
    s.b.set_webkit_on(false);
    assert!(moves.follow(&mut s.b, &|_| true, HashSet::new()).changed);
    assert_eq!(s.b.tabs[&id].engine.as_deref(), Some("chromium"));
}

#[test]
fn a_link_to_a_streaming_site_moves_there_and_not_back_and_forth() {
    let mut s = setup(json!({}));
    let id = s.first();
    s.b.keep_engine(&id, "chromium");
    let mut moves = PageEngines::default();
    let mut go = |s: &Setup, token: u64, engine: &str, url: &str, loading: bool| {
        moves.navigated(&s.b, &id, token, engine, url, loading)
    };
    assert!(!go(&s, 1, "chromium", "https://example.com/", false).new_page);
    assert!(!go(&s, 1, "chromium", "https://example.com/#part", false).new_page);
    let there = go(&s, 1, "chromium", "https://www.netflix.com/title/1", true);
    assert!(there.new_page);
    assert_eq!(
        there.follow,
        Some(("webkit".into(), "https://example.com/".into()))
    );
    // The other engine's view starts over: its first page isn't a link followed.
    assert_eq!(
        go(&s, 2, "webkit", "https://www.netflix.com/title/1", false).follow,
        None
    );
    assert_eq!(
        go(&s, 2, "webkit", "https://example.com/", false).follow,
        None,
        "a site with no answer keeps the linking page's engine"
    );
    assert_eq!(
        go(&s, 3, "chromium", "https://example.com/", false).follow,
        None
    );
    assert_eq!(
        go(&s, 3, "chromium", "https://www.netflix.com/title/2", false).follow,
        None,
        "not again within ten seconds"
    );
}

#[test]
fn a_streaming_site_redirect_respects_reopen_in_chromium() {
    let mut s = setup(json!({}));
    let id = s.open("https://mubi.com/", "chromium");
    s.b.keep_engine_pick(&id, "chromium", "mubi.com");
    let mut moves = PageEngines::default();
    moves.navigated(&s.b, &id, 1, "chromium", "https://mubi.com/", false);
    let next = moves.navigated(&s.b, &id, 1, "chromium", "https://www.mubi.com/films", true);
    assert_eq!(next.follow, None);
    assert_eq!(moves.protected_video(&s.b, &id), ProtectedVideo::Explain);
}

#[test]
fn a_moved_page_gets_its_storage_and_scroll_back_in_the_new_engine_only() {
    let mut s = setup(json!({}));
    let id = s.first();
    let mut moves = PageEngines::default();
    let storage = PageStorage {
        local: vec![("a".into(), "1".into())],
        session: vec![],
    };
    moves.carry_page(
        &id,
        "webkit",
        "https://example.com",
        Some((0., 320.)),
        Some(storage),
    );
    let old = moves.navigated(&s.b, &id, 1, "chromium", "https://example.com/", false);
    assert!(old.scripts.is_empty());
    s.b.move_to_engine(&id, "webkit", "https://example.com/");
    let loading = moves.navigated(&s.b, &id, 2, "webkit", "https://example.com/", true);
    assert!(loading.scripts.is_empty() && !loading.loaded);
    let loaded = moves.navigated(&s.b, &id, 2, "webkit", "https://example.com/", false);
    assert!(loaded.loaded);
    assert_eq!(loaded.scripts.len(), 2);
    assert!(loaded.scripts[0].contains("localStorage"));
    assert!(loaded.scripts[1].contains("y = 320"));
    let again = moves.navigated(&s.b, &id, 2, "webkit", "https://example.com/", false);
    assert!(again.scripts.is_empty(), "once");
}

#[test]
fn stalled_protected_video_moves_asks_or_stays() {
    let stalled = |settings: Value| {
        let s = setup(settings);
        PageEngines::default().protected_video(&s.b, &s.first())
    };
    let site = || ProtectedVideo::Move {
        site: "https://example.com".into(),
    };
    assert_eq!(stalled(json!({})), site());
    assert_eq!(
        stalled(json!({ "protectedVideoFallback": "ask" })),
        ProtectedVideo::Offer("example.com".into())
    );
    for settings in [
        json!({ "protectedVideoFallback": "stay" }),
        json!({ "engineMode": "chromium" }),
        json!({ "siteEngines": { "example.com": "chromium" } }),
    ] {
        assert_eq!(stalled(settings), ProtectedVideo::Explain);
    }
    assert_eq!(
        stalled(json!({"defaultEngine":"webkit"})),
        ProtectedVideo::Nothing
    );
    let mut s = setup(json!({}));
    let id = s.first();
    let mut moves = PageEngines::default();
    s.b.set_webkit_on(false);
    assert_eq!(moves.protected_video(&s.b, &id), ProtectedVideo::Explain);
    s.b.set_webkit_on(true);
    s.b.keep_engine_pick(&id, "chromium", "example.com");
    moves.reopened(&id, "chromium", "example.com");
    assert_eq!(moves.protected_video(&s.b, &id), ProtectedVideo::Explain);
    moves.navigated(&s.b, &id, 1, "chromium", "https://elsewhere.test/", false);
    assert_eq!(moves.protected_video(&s.b, &id), site());
    assert!(moves.video_moving(&id));
    assert!(!moves.video_moving(&id));
    assert_eq!(moves.protected_video(&s.b, &id), ProtectedVideo::Nothing);
    assert!(moves.allow_video_move(&s.b, &id, false));
    s.set("protectedVideoFallback", json!("ask"));
    assert!(!moves.allow_video_move(&s.b, &id, false));
    assert!(moves.allow_video_move(&s.b, &id, true));
    s.set("protectedVideoFallback", json!("stay"));
    assert!(!moves.allow_video_move(&s.b, &id, true));
    s.set("protectedVideoFallback", json!("move"));
    moves.video_finished(&id, "https://example.com", false);
    assert_eq!(moves.protected_video(&s.b, &id), site());
    assert_eq!(
        moves
            .offer_answered(&s.b, &id, OfferAnswer::Open)
            .as_deref(),
        Some("https://example.com")
    );
    assert_eq!(moves.offer_answered(&s.b, &id, OfferAnswer::Stay), None);
    assert_eq!(
        moves.protected_video(&s.b, &id),
        ProtectedVideo::Nothing,
        "declined for this run"
    );
}

#[test]
fn sign_ins_go_along_only_where_the_setting_says_and_never_privately() {
    let mut s = setup(json!({}));
    let id = s.first();
    let carry = carry_of(&s.b, &id, "chromium", "webkit").unwrap();
    assert_eq!(
        (carry.site.as_str(), carry.origin.as_str()),
        ("example.com", "https://example.com")
    );
    let private = s.b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://example.com/".into()),
        ..Default::default()
    });
    let tab = s.b.active_tab_id(&private, None).unwrap();
    assert_eq!(carry_of(&s.b, &tab, "chromium", "webkit"), None);
    s.set("engineSwitchCarriesSignIns", json!(false));
    assert_eq!(carry_of(&s.b, &id, "chromium", "webkit"), None);
}

#[test]
fn blocked_cookies_prevent_sign_in_carry() {
    let site = |value: &str| {
        let answer = json!({ "settings": { "cookies": { "value": value, "isDefault": false } } });
        serde_json::from_value::<SiteSettings>(answer).unwrap()
    };
    assert!(!cookies_may_carry(&site("block")));
    assert!(cookies_may_carry(&site("allow")));
    assert!(cookies_may_carry(&SiteSettings::default()));
}

#[test]
fn a_carry_writes_and_removes_only_so_many_cookies_at_once() {
    let source: Vec<_> = (0..MAX_CARRIED + 1)
        .map(|n| cookie(&format!("source-{n}"), "value"))
        .collect();
    let mut target = vec![cookie("signed-out", "old")];
    let plan = plan_carry(&source, &target, &keys(&target));
    assert_eq!(plan.set.len(), MAX_CARRIED);
    assert_eq!(plan.remove[0].name, "signed-out", "a sign-out still goes");
    // The cookie past the limit is still the source's, so its older copy isn't removed as a sign-out.
    let last = &source[MAX_CARRIED];
    target.push(cookie(&last.name, "old"));
    let plan = plan_carry(&source, &target, &keys(&target));
    assert_eq!(plan.remove.len(), 1);
    // Cookies both already have don't use the limit up.
    let target: Vec<_> = source[..MAX_CARRIED].to_vec();
    let plan = plan_carry(&source, &target, &keys(&target));
    assert_eq!(names(&plan.set), [format!("{}=value", last.name)]);
}

#[test]
fn a_cookie_the_other_engine_refused_is_not_taken_for_a_sign_out_on_the_way_back() {
    let source = [cookie("sid", "a"), cookie("refused", "b")];
    let after = [cookie("sid", "a"), cookie("theme", "dark")];
    let known = carried(&source, &after, &BTreeSet::new());
    assert_eq!(known, keys(&[cookie("sid", "")]));
    let back = plan_carry(&after, &source, &known);
    assert!(back.remove.is_empty());
}

#[test]
fn a_sign_out_that_didnt_go_through_is_tried_again() {
    let both = keys(&[cookie("sid", "")]);
    let known = carried(&[], &[cookie("sid", "a")], &both);
    assert_eq!(
        plan_carry(&[], &[cookie("sid", "a")], &known).remove.len(),
        1
    );
    assert!(carried(&[], &[], &both).is_empty());
}
