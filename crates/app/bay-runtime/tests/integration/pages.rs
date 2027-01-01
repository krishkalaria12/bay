//! The page plan and page events against the store: components/window/TabPageCard.tsx's mounting and handlers, and
//! lib/tabNavigation.ts's hand-offs.

use bay_runtime::open::{FolderMode, open_folder};
use bay_runtime::{Change, PageEvent, PageOp, Pages};
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use serde_json::json;

use super::browser;

fn window(b: &mut Browser, url: &str) -> (String, String) {
    let w = b.create_window(CreateWindow {
        url: Some(url.into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    (w, tab)
}

fn created(ops: &[PageOp]) -> Vec<(String, Option<String>)> {
    ops.iter()
        .filter_map(|op| match op {
            PageOp::Create(spec) => Some((spec.window_id.clone(), spec.url.clone())),
            _ => None,
        })
        .collect()
}

fn event(name: &str, payload: serde_json::Value) -> PageEvent {
    if name == "navigation" {
        let mut report = navigation_report();
        report
            .as_object_mut()
            .unwrap()
            .extend(payload.as_object().unwrap().clone());
        return PageEvent::parse(name, &report).unwrap();
    }
    PageEvent::parse(name, &payload).unwrap()
}

fn navigation_report() -> serde_json::Value {
    json!({"url":"","title":"","canGoBack":false,"canGoForward":false,
        "isLoading":false,"networkAuthentication":false,"themeColor":null})
}

#[test]
fn little_bay_only_hands_off_the_live_page_within_a_profile() {
    let mut b = browser();
    let small = b.create_window(CreateWindow {
        small: true,
        url: Some("https://example.com/".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&small, None).unwrap();
    let original = b.windows[&small].space_id.clone();
    let shared = b.create_space("Shared", None, None, None, Some(&original));
    let work = b.create_space("Work", None, None, None, None);
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.live.get_mut(&tab).unwrap().playing_audio = true;

    assert!(b.switch_little_bay_space(&small, &shared));
    let ops = pages.plan(&b, false, &|_| true);
    let [PageOp::Remove { hand_off: true, .. }, PageOp::Create(spec)] = ops.as_slice() else {
        panic!("expected a live handoff, got {ops:?}");
    };
    assert_eq!(spec.profile, b.engine_profile(&original));
    assert!(b.live[&tab].playing_audio);

    assert!(b.switch_little_bay_space(&small, &work));
    let ops = pages.plan(&b, false, &|_| true);
    let [
        PageOp::Remove {
            hand_off: false, ..
        },
        PageOp::Create(spec),
        PageOp::Release { tab_id },
    ] = ops.as_slice()
    else {
        panic!("expected to release the old profile’s page, got {ops:?}");
    };
    assert_eq!(tab_id, &tab);
    assert_eq!(spec.window_id, small);
    assert_eq!(spec.profile, b.engine_profile(&work));
    assert_eq!(spec.url.as_deref(), Some("https://example.com/"));
    assert!(spec.adopt_id.is_none());
    assert!(!b.live[&tab].playing_audio);
}

#[test]
fn protected_video_hints_and_offers_end_with_the_document() {
    let mut b = browser();
    let url = "https://example.com/";
    let (_, tab) = window(&mut b, url);
    let mut pages = Pages::default();
    let nav = |loading| event("navigation", json!({"url":url,"isLoading":loading}));
    pages.apply(&mut b, &tab, nav(false), false);
    pages.facts_mut(&tab).protected_video_refused = true;
    pages.facts_mut(&tab).engine_offer = Some("example.com".into());
    pages.apply(&mut b, &tab, nav(false), false);
    assert!(pages.facts(&tab).protected_video_refused);
    pages.apply(&mut b, &tab, nav(true), false);
    assert!(!pages.facts(&tab).protected_video_refused);
    assert!(pages.facts(&tab).engine_offer.is_none());
}

#[test]
fn forbidden_recovery_tracks_only_the_current_chromium_document() {
    let mut b = browser();
    b.set_webkit_on(true);
    let url = "https://www.ebay.com/";
    let (_, tab) = window(&mut b, url);
    let mut pages = Pages::default();
    let nav = |loading| event("navigation", json!({"url":url,"isLoading":loading}));
    let refused = |address: &str| event("httpForbidden", json!({"url":address}));
    pages.apply(&mut b, &tab, nav(false), false);
    assert_eq!(
        pages.apply(&mut b, &tab, refused("https://other.test/"), false),
        Change::Nothing
    );
    assert_eq!(
        pages.apply(&mut b, &tab, refused(url), false),
        Change::Facts
    );
    assert_eq!(pages.facts(&tab).forbidden_url.as_deref(), Some(url));
    assert_eq!(b.tab_engine(&tab), "chromium");
    assert_eq!(b.site_rule(url), None);

    // Title updates don't dismiss the choice. Even a same-address reload does.
    pages.apply(&mut b, &tab, nav(false), false);
    assert!(pages.facts(&tab).forbidden_url.is_some());
    pages.apply(&mut b, &tab, nav(true), false);
    pages.apply(&mut b, &tab, nav(false), false);
    assert!(pages.facts(&tab).forbidden_url.is_none());
    pages.apply(&mut b, &tab, refused(url), false);
    pages.apply(
        &mut b,
        &tab,
        event("navigation", json!({"url":"https://other.test/"})),
        false,
    );
    assert!(pages.facts(&tab).forbidden_url.is_none());

    b.set_webkit_on(false);
    pages.apply(&mut b, &tab, nav(false), false);
    assert_eq!(
        pages.apply(&mut b, &tab, refused(url), false),
        Change::Nothing
    );
}

#[test]
fn a_discarded_tab_keeps_its_icon_through_restore_without_loading() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.example/");
    b.new_tab(
        &w,
        NewTab {
            url: Some("https://b.example/".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let mut life = bay_runtime::lifecycle::Lifecycle::default();
    let icon = "https://a.example/icon.png";
    for report in [
        PageEvent::Favicon(icon.into()),
        PageEvent::Discarded {
            url: b.tabs[&tab].url.clone(),
        },
        PageEvent::Favicon(String::new()),
    ] {
        if life.accept_page_event(&tab, &report) {
            pages.apply(&mut b, &tab, report, false);
        }
    }
    assert!(life.discarded.contains(&tab));
    assert_eq!(b.tabs[&tab].favicon.as_deref(), Some(icon));
    assert!(pages.plan(&b, false, &|_| true).is_empty());

    let mut restored = browser();
    let session = b.to_session_json().unwrap();
    restored.hydrate(serde_json::from_str(&session).unwrap(), true);
    assert_eq!(restored.tabs[&tab].favicon.as_deref(), Some(icon));
    assert!(!restored.tabs[&tab].wants_page());

    assert!(life.accept_page_event(&tab, &event("ready", json!({"browserId":1,"tabId":1}))));
    assert!(life.accept_page_event(&tab, &PageEvent::Favicon(String::new())));
}

#[test]
fn favicons_follow_the_current_document_and_accept_removal_reports() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    b.favicon_changed(&tab, "https://a.example/icon.png");
    b.navigated(&tab, "https://a.example/#section", "A", Default::default());
    assert_eq!(
        b.tabs[&tab].favicon.as_deref(),
        Some("https://a.example/icon.png")
    );

    b.navigated(&tab, "https://b.example/", "B", Default::default());
    assert!(b.tabs[&tab].favicon.is_none(), "B must not retain A's icon");
    b.favicon_changed(&tab, "https://b.example/icon.png");
    pages.apply(&mut b, &tab, PageEvent::Favicon(String::new()), false);
    assert!(
        b.tabs[&tab].favicon.is_none(),
        "an empty report removes the selected icon"
    );
}

#[test]
fn a_pending_site_change_masks_the_old_icon_until_cancellation_or_commit() {
    use bay_runtime::tab_icon::show_globe;

    let mut b = browser();
    let source = "https://a.example/";
    let (_, tab) = window(&mut b, source);
    let mut pages = Pages::default();
    let icon = "https://a.example/icon.png";
    b.favicon_changed(&tab, icon);
    let pending = || {
        event(
            "navigation",
            json!({"url":source,"isLoading":true,"pendingSiteChange":true}),
        )
    };

    pages.apply(&mut b, &tab, pending(), false);
    assert!(show_globe(&b, &tab));
    assert_eq!(b.tabs[&tab].url, source);
    assert_eq!(b.tabs[&tab].favicon.as_deref(), Some(icon));
    b.tabs[&tab].custom_icon = Some("⭐".into());
    assert!(!show_globe(&b, &tab));
    b.tabs[&tab].custom_icon = None;

    let cancelled = event("navigation", json!({"url":source,"isLoading":false}));
    pages.apply(&mut b, &tab, cancelled, false);
    assert!(!show_globe(&b, &tab));
    assert_eq!(b.tabs[&tab].favicon.as_deref(), Some(icon));

    pages.apply(&mut b, &tab, pending(), false);
    let commit = event(
        "navigation",
        json!({"url":"https://b.example/","isLoading":true}),
    );
    pages.apply(&mut b, &tab, commit, false);
    assert!(!show_globe(&b, &tab));
    assert!(b.tabs[&tab].favicon.is_none());
}

#[test]
fn reopening_a_split_gives_every_unowned_pane_a_page_in_the_destination_window() {
    let mut b = browser();
    let (original, first) = window(&mut b, "https://first.example/");
    let second = b
        .new_tab(
            &original,
            NewTab {
                url: Some("https://second.example/".into()),
                ..Default::default()
            },
        )
        .unwrap();
    b.create_split(&[first.clone(), second.clone()], "horizontal")
        .unwrap();
    b.close_window(&original);
    let (destination, _) = window(&mut b, "https://destination.example/");
    b.activate(&first, Some(&destination));
    b.wake_shown_panes();
    let ops = Pages::default().plan(&b, false, &|_| true);
    for tab in [&first, &second] {
        assert!(
            ops.iter().any(|op| matches!(op, PageOp::Create(spec)
            if &spec.tab_id == tab && spec.window_id == destination)),
            "{ops:?}"
        );
    }
    let (other, _) = window(&mut b, "https://other.example/");
    b.activate(&second, Some(&other));
    b.wake_shown_panes();
    assert_eq!(
        b.tabs[&second].window_id, other,
        "a pane owned by a live window stays there"
    );
}

#[test]
fn a_window_tab_gets_one_page_loading_its_address() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    let ops = pages.plan(&b, false, &|_| true);
    assert_eq!(
        created(&ops),
        [(w.clone(), Some("https://a.com".to_owned()))]
    );
    let PageOp::Create(spec) = &ops[0] else {
        unreachable!()
    };
    assert_eq!(
        (spec.tab_id.as_str(), spec.profile.as_str()),
        (tab.as_str(), "")
    );
    assert!(
        pages.plan(&b, false, &|_| true).is_empty(),
        "nothing changes the second time"
    );
}

#[test]
fn navigating_sends_the_load_once() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.navigate(&tab, "https://b.com", true);
    let ops = pages.plan(&b, false, &|_| true);
    assert_eq!(
        ops,
        [PageOp::Load {
            tab_id: tab.clone(),
            url: "https://b.com".into(),
            user_initiated: true
        }]
    );
    assert!(pages.plan(&b, false, &|_| true).is_empty());
}

#[test]
fn a_fresh_page_reports_blank_before_its_address() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let blank = json!({ "url": "about:blank", "title": "", "isLoading": false });
    pages.apply(&mut b, &tab, event("navigation", blank), false);
    assert_eq!(
        b.tabs[&tab].url, "https://a.com",
        "the blank report is the view's, not the tab's"
    );
    assert!(b.live[&tab].is_loading);
    let page =
        json!({ "url": "https://a.com/home", "title": "A", "canGoBack": true, "isLoading": false });
    pages.apply(&mut b, &tab, event("navigation", page), false);
    assert_eq!(
        (b.tabs[&tab].url.as_str(), b.tabs[&tab].title.as_str()),
        ("https://a.com/home", "A")
    );
    assert!(b.live[&tab].can_go_back && !b.live[&tab].is_loading);
}

#[test]
fn engine_pages_are_the_apps_names_both_ways() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.navigate(&tab, "bay://settings", true);
    let ops = pages.plan(&b, false, &|_| true);
    assert!(
        matches!(&ops[..], [PageOp::Load { url, .. }] if url == "chrome://settings"),
        "{ops:?}"
    );
    pages.apply(
        &mut b,
        &tab,
        event(
            "navigation",
            json!({ "url": "chrome://settings/", "title": "Settings" }),
        ),
        false,
    );
    assert_eq!(b.tabs[&tab].url, "bay://settings/");
}

#[test]
fn the_apps_own_pages_have_no_web_page() {
    let mut b = browser();
    window(&mut b, "bay://history");
    assert!(created(&Pages::default().plan(&b, false, &|_| true)).is_empty());
}

#[test]
fn a_moved_tab_hands_its_page_to_its_new_window() {
    let mut b = browser();
    let (one, tab) = window(&mut b, "https://a.com");
    b.new_tab(
        &one,
        NewTab {
            url: Some("https://b.com".into()),
            background: true,
            ..Default::default()
        },
    );
    let (two, _) = window(&mut b, "https://c.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.move_tabs_to_window(std::slice::from_ref(&tab), Some(&two));
    let ops = pages.plan(&b, false, &|_| true);
    assert_eq!(
        ops[0],
        PageOp::Remove {
            tab_id: tab.clone(),
            window_id: one,
            hand_off: true
        },
        "{ops:?}"
    );
    assert!(
        matches!(&ops[1], PageOp::Create(spec) if spec.tab_id == tab && spec.window_id == two),
        "{ops:?}"
    );
    assert_eq!(pages.window_of(&tab), Some(two.as_str()));
}

#[test]
fn a_closed_tab_closes_its_page_and_a_parked_one_is_released() {
    let mut b = browser();
    let (one, tab) = window(&mut b, "https://a.com");
    let other = b
        .new_tab(
            &one,
            NewTab {
                url: Some("https://b.com".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    let (two, _) = window(&mut b, "https://c.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.close_tab(&other);
    assert_eq!(
        pages.plan(&b, false, &|_| true),
        [PageOp::Remove {
            tab_id: other,
            window_id: one.clone(),
            hand_off: false
        }]
    );
    b.move_tabs_to_window(std::slice::from_ref(&tab), Some(&two));
    pages.plan(&b, false, &|_| true);
    b.close_tab(&tab);
    let ops = pages.plan(&b, false, &|_| true);
    assert!(
        ops.contains(&PageOp::Release {
            tab_id: tab.clone()
        }),
        "{ops:?}"
    );
}

#[test]
fn muting_reaches_the_page() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.set_muted(std::slice::from_ref(&tab), true);
    assert_eq!(
        pages.plan(&b, false, &|_| true),
        [PageOp::SetMuted {
            tab_id: tab,
            muted: true
        }]
    );
}

#[test]
fn a_link_opened_behind_is_a_tab_of_its_opener() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let request =
        json!({ "url": "https://b.com/", "disposition": "background", "adoptId": "tab:7" });
    pages.apply(&mut b, &tab, event("openWindow", request), false);
    assert_eq!(
        b.active_tab_id(&w, None).as_deref(),
        Some(tab.as_str()),
        "the window keeps its tab"
    );
    let opened = b.tabs.values().find(|t| t.id != tab).expect("a new tab");
    assert_eq!(opened.opener_id.as_deref(), Some(tab.as_str()));
    assert_eq!(opened.adopt_id.as_deref(), Some("tab:7"));
    let ops = pages.plan(&b, false, &|_| true);
    assert!(
        matches!(&ops[..], [PageOp::Create(spec)] if spec.adopt_id.as_deref() == Some("tab:7")),
        "{ops:?}"
    );
}

#[test]
fn a_page_closing_itself_closes_its_tab_unless_the_app_is_quitting() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let other = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://b.com".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let mut pages = Pages::default();
    pages.apply(&mut b, &tab, PageEvent::WindowClose, true);
    assert!(b.tabs.contains_key(&tab));
    pages.apply(&mut b, &other, PageEvent::WindowClose, false);
    assert!(!b.tabs.contains_key(&other));
}

#[test]
fn quitting_hands_no_page_off() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    b.close_window(&w);
    assert_eq!(
        pages.plan(&b, true, &|_| true),
        [PageOp::Remove {
            tab_id: tab,
            window_id: w,
            hand_off: false
        }]
    );
}

#[test]
fn a_window_not_on_screen_yet_gets_its_pages_once_it_is() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    assert!(pages.plan(&b, false, &|_| false).is_empty());
    let ops = pages.plan(&b, false, &|id| id == w);
    assert!(
        matches!(&ops[..], [PageOp::Create(spec)] if spec.tab_id == tab),
        "{ops:?}"
    );
}

#[test]
fn only_a_swiping_window_warms_its_neighbours_until_release_or_cancellation() {
    use bay_runtime::lifecycle::{FREEZE_AFTER_MS, Lifecycle};

    let mut b = browser();
    let (w, left) = window(&mut b, "https://a.com");
    let middle = b.create_space("Work", None, None, None, None);
    let right = b.create_space("Reading", None, None, None, None);
    let mut open = |space: &str, url: &str| {
        b.advance(100.);
        b.switch_space(&w, space);
        b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let right_tab = open(&right, "https://c.com");
    let center = open(&middle, "https://b.com");
    let (other, _) = window(&mut b, "https://d.com");
    // Mount both neighbours before the swipe. The other window's page is still foreground.
    let mut pages = Pages::default();
    pages.system.physical_memory = 16 << 30;
    let plan = |pages: &mut Pages, b: &Browser| pages.plan(b, false, &|_| true);
    let initial = plan(&mut pages, &b);
    b.switch_space(&other, &middle);
    for id in [&left, &center, &right_tab] {
        assert!(
            initial
                .iter()
                .any(|op| matches!(op, PageOp::Create(spec) if spec.tab_id == *id && !spec.warm)),
            "{initial:?}"
        );
    }
    let mut neighbours = [left.clone(), right_tab];
    neighbours.sort();
    let previews = |warm| {
        neighbours
            .clone()
            .map(|tab_id| PageOp::SetWarm { tab_id, warm })
    };

    pages.set_space_swiping(&w, true);
    assert_eq!(plan(&mut pages, &b), previews(true));
    assert!(plan(&mut pages, &b).is_empty());
    pages.battery_saver_active = true;
    assert_eq!(plan(&mut pages, &b), previews(false));
    pages.set_space_swiping(&w, false);
    pages.set_space_swiping(&w, true);
    assert!(plan(&mut pages, &b).is_empty());
    pages.battery_saver_active = false;
    assert_eq!(plan(&mut pages, &b), previews(true));

    // Cancelling leaves both neighbours hidden and the oldest eligible to freeze.
    pages.set_space_swiping(&w, false);
    assert_eq!(plan(&mut pages, &b), previews(false));
    let mut life = Lifecycle::new(0.);
    life.track_shown(&b, &neighbours, 0.);
    assert!(
        life.freeze_candidates(&b, &Default::default(), &neighbours, FREEZE_AFTER_MS)
            .contains(&left)
    );

    pages.set_space_swiping(&w, true);
    assert_eq!(plan(&mut pages, &b), previews(true));
    pages.set_space_swiping(&w, false);
    b.switch_space(&w, &right);
    assert_eq!(plan(&mut pages, &b), previews(false));
    assert!(plan(&mut pages, &b).is_empty());
}

#[test]
fn back_past_a_page_opened_from_a_new_tab_shows_the_new_tab_and_forward_brings_it_back() {
    let mut b = browser();
    let w = b.create_window(CreateWindow::default());
    let tab = b.active_tab_id(&w, None).unwrap();
    let mut pages = Pages::default();
    assert!(
        pages.plan(&b, false, &|_| true).is_empty(),
        "a New Tab page has no page"
    );
    b.navigate(&tab, "https://a.com", true);
    pages.plan(&b, false, &|_| true);
    let page = json!({ "url": "https://a.com/", "title": "A", "canGoBack": false });
    pages.apply(&mut b, &tab, event("navigation", page), false);
    assert!(pages.facts(&tab).back_to_new_tab);

    assert!(b.show_new_tab(&tab, None));
    assert_eq!(b.tabs[&tab].url, "", "the New Tab page shows");
    assert!(
        pages.plan(&b, false, &|_| true).is_empty(),
        "the page stays behind it, unloaded nowhere"
    );
    let again = json!({ "url": "https://a.com/", "title": "A again" });
    pages.apply(&mut b, &tab, event("navigation", again), false);
    assert_eq!(
        b.tabs[&tab].url, "",
        "a report of the kept page leaves the New Tab page up"
    );

    assert!(b.hide_new_tab(&tab));
    assert_eq!(
        (b.tabs[&tab].url.as_str(), b.tabs[&tab].title.as_str()),
        ("https://a.com/", "A again")
    );
    assert!(b.tabs[&tab].new_tab_history.is_none());
    assert!(
        pages.plan(&b, false, &|_| true).is_empty(),
        "Forward shows the page it kept, with no load"
    );
}

#[test]
fn a_tab_opened_with_an_address_has_no_new_tab_to_go_back_to() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let page = json!({ "url": "https://a.com/", "title": "A" });
    pages.apply(&mut b, &tab, event("navigation", page), false);
    assert!(!pages.facts(&tab).back_to_new_tab);
}

#[test]
fn a_tab_going_to_an_app_page_takes_its_address_and_title() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://example.com/");
    b.navigate(&tab, "bay://history?q=cats", true);
    assert_eq!(b.tabs[&tab].url, "https://example.com/");
    assert!(bay_runtime::pages::sync_internal_page(&mut b, &tab));
    let t = &b.tabs[&tab];
    assert_eq!(
        (t.url.as_str(), t.title.as_str()),
        ("bay://history?q=cats", "History")
    );
    assert!(!b.live[&tab].is_loading);
    // Once settled, nothing changes.
    assert!(!bay_runtime::pages::sync_internal_page(&mut b, &tab));
}

#[test]
fn a_web_page_is_left_alone() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://example.com/");
    assert!(!bay_runtime::pages::sync_internal_page(&mut b, &tab));
    assert_eq!(b.tabs[&tab].url, "https://example.com/");
}

#[test]
fn a_report_says_how_far_it_reached() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let mut apply =
        |b: &mut Browser, name: &str, payload| pages.apply(b, &tab, event(name, payload), false);
    let link = json!({ "text": "https://a.com/next" });
    assert_eq!(apply(&mut b, "status", link.clone()), Change::Facts);
    assert_eq!(
        apply(&mut b, "status", link),
        Change::Nothing,
        "the same link again"
    );
    assert_eq!(
        apply(&mut b, "contentBlocked", json!({ "count": 3 })),
        Change::Facts
    );
    assert_eq!(
        apply(&mut b, "contentBlocked", json!({ "count": 3 })),
        Change::Nothing
    );
    assert_eq!(
        apply(&mut b, "fullscreen", json!({ "fullscreen": false })),
        Change::Nothing
    );
    assert_eq!(
        apply(&mut b, "fullscreenPip", json!({ "frame": false })),
        Change::Nothing
    );
    assert_eq!(
        apply(
            &mut b,
            "fullscreenReturn",
            json!({ "restored": true, "live": false })
        ),
        Change::Nothing
    );
    assert_eq!(apply(&mut b, "unresponsive", json!({})), Change::Facts);
    assert_eq!(
        apply(&mut b, "progress", json!({ "progress": 0.5 })),
        Change::Progress
    );
    assert_eq!(b.live[&tab].progress, 0.5);
    assert_eq!(
        apply(&mut b, "progress", json!({ "progress": 0.5 })),
        Change::Nothing
    );
    assert_eq!(
        apply(&mut b, "swipe", json!({ "phase": "changed" })),
        Change::Nothing
    );
    let page = json!({ "url": "https://a.com/", "title": "A", "isLoading": false });
    assert_eq!(apply(&mut b, "navigation", page), Change::Store);
    assert_eq!(apply(&mut b, "zoom", json!({ "zoom": 1.5 })), Change::Store);
}

#[test]
fn document_epochs_ignore_native_title_updates_but_reject_same_url_reloads() {
    use bay_runtime::pages::{DocumentEpoch, Navigation};
    let mut epoch = DocumentEpoch::default();
    let mut report = Navigation {
        url: "https://example.test/article".into(),
        document_epoch: Some(7),
        ..Default::default()
    };
    epoch.observe(&report);
    let first = epoch.epoch();
    report.title = "A changing title".into();
    report.is_loading = true;
    epoch.observe(&report);
    assert_eq!(
        epoch.epoch(),
        first,
        "state reports preserve native document identity"
    );
    report.url.push_str("#section");
    epoch.observe(&report);
    assert_eq!(
        epoch.epoch(),
        first,
        "native same-document changes preserve the capture"
    );
    report.document_epoch = Some(8);
    epoch.observe(&report);
    assert_ne!(
        epoch.epoch(),
        first,
        "a real reload invalidates the old document"
    );
    let reloaded = epoch.epoch();
    report.url = "https://example.test/another-account".into();
    epoch.observe(&report);
    assert_ne!(
        epoch.epoch(),
        reloaded,
        "SPA routes cannot reuse the previous account's answers"
    );
}

#[test]
fn older_engine_document_epochs_use_loading_starts_and_document_urls() {
    use bay_runtime::pages::{DocumentEpoch, Navigation};
    let mut epoch = DocumentEpoch::default();
    let mut report = Navigation {
        url: "https://example.test/article".into(),
        ..Default::default()
    };
    epoch.observe(&report);
    let first = epoch.epoch();
    report.title = "New title".into();
    epoch.observe(&report);
    report.url.push_str("#part");
    epoch.observe(&report);
    assert_eq!(epoch.epoch(), first);
    report.is_loading = true;
    epoch.observe(&report);
    let reload = epoch.epoch();
    assert_ne!(reload, first, "same-URL reload starts are distinct");
    report.title = "Loading title".into();
    epoch.observe(&report);
    assert_eq!(epoch.epoch(), reload);
    epoch.requested();
    assert_ne!(
        epoch.epoch(),
        reload,
        "explicit loads invalidate before any callback"
    );
}

#[test]
fn opening_an_internal_page_reuses_the_windows_existing_tab() {
    let mut b = browser();
    let (w, first) = window(&mut b, "https://example.com/");
    bay_runtime::pages::open_internal_page(&mut b, &w, "downloads");
    let downloads = b.active_tab_id(&w, None).unwrap();
    assert_ne!(downloads, first);
    assert_eq!(
        b.tabs[&downloads].destination(),
        "bay://library?q=downloads"
    );
    b.activate(&first, Some(&w));
    bay_runtime::pages::open_internal_page(&mut b, &w, "downloads");
    assert_eq!(b.active_tab_id(&w, None), Some(downloads));
    assert_eq!(b.view_tab_ids(&w, None).len(), 2);
}

#[test]
fn explicit_peek_works_in_ordinary_tabs_without_automatic_peeks() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.example/");
    b.update_settings([("peekLinksFromPinnedTabs".into(), json!(false))]);
    let mut pages = Pages::default();
    for url in ["https://a.example/same", "http://b.example/other"] {
        let request = event(
            "peekLink",
            json!({"url":url,"explicit":true,"point":{"x":1,"y":2}}),
        );
        assert_eq!(pages.apply(&mut b, &tab, request, false), Change::Store);
        let peek = b.shown_peek(&w).unwrap();
        assert_eq!(peek.from_id, tab);
        assert_eq!(peek.at, Some((1., 2.)));
        assert_eq!(b.tabs[&peek.tab_id].destination(), url);
        assert_eq!(b.active_tab_id_ref(&w, None), Some(tab.as_str()));
        assert_eq!(b.tabs[&tab].destination(), "https://a.example/");
        b.close_peek(&w);
    }
    b.pin_tabs(std::slice::from_ref(&tab), true);
    let request = event(
        "peekLink",
        json!({"url":"https://a.example/inbox","explicit":true}),
    );
    pages.apply(&mut b, &tab, request, false);
    assert_eq!(b.keep_peek(&w), Some(w.clone()));
    let kept = b.active_tab_id(&w, None).unwrap();
    assert_eq!(b.tabs[&kept].destination(), "https://a.example/inbox");
    assert!(b.tabs[&kept].peek_of.is_none());
}

#[test]
fn explicit_peek_rejects_non_web_links_and_preserves_private_windows() {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        url: Some("https://a.example/".into()),
        incognito: true,
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    let mut pages = Pages::default();
    let peek = |url: &str| event("peekLink", json!({"url":url,"explicit":true}));
    for url in [
        "javascript:alert(1)",
        "http://",
        "bay://settings",
        "file:///tmp/a",
    ] {
        assert_eq!(pages.apply(&mut b, &tab, peek(url), false), Change::Nothing);
    }
    assert_eq!(b.windows.len(), 1);
    pages.apply(&mut b, &tab, peek("https://b.example/"), false);
    assert!(b.shown_peek(&w).is_none());
    assert_eq!(b.windows.len(), 2);
    assert!(b.windows.values().all(|w| w.incognito));
}

#[test]
fn switching_parents_never_recreates_or_navigates_their_live_previews() {
    let mut b = browser();
    let mut pages = Pages::default();
    let (w, a) = window(&mut b, "https://a.test");
    let first = b.open_peek(&a, "https://one.test", None, None).unwrap();
    pages.plan(&b, false, &|_| true);
    let b_id = b
        .new_tab(
            &w,
            NewTab {
                url: Some("https://b.test".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let second = b.open_peek(&b_id, "https://two.test", None, None).unwrap();
    let ops = pages.plan(&b, false, &|_| true);
    assert!(
        !ops.iter()
            .any(|op| matches!(op, PageOp::Remove { tab_id, .. } if tab_id == &first))
    );
    for parent in [&a, &b_id, &a, &b_id] {
        b.activate(parent, Some(&w));
        assert!(pages.plan(&b, false, &|_| true).is_empty());
        let shown = bay_runtime::lifecycle::shown_tabs(&b);
        assert_eq!(shown.contains(&first), parent == &a);
        assert_eq!(shown.contains(&second), parent == &b_id);
    }
    b.close_tab(&a);
    let ops = pages.plan(&b, false, &|_| true);
    assert!(ops.iter().any(
        |op| matches!(op, PageOp::Remove { tab_id, hand_off: false, .. } if tab_id == &first)
    ));
    assert!(
        !ops.iter()
            .any(|op| matches!(op, PageOp::Remove { tab_id, .. } if tab_id == &second))
    );
}

#[test]
fn background_batch_promotes_visible_cancels_closed_and_releases_stalled_slots() {
    let mut b = browser();
    let (w, active) = window(&mut b, "https://foreground.example/");
    let mut pages = Pages::default();
    pages.system.physical_memory = 16 << 30;
    let mut ids = Vec::new();
    for i in 0..7 {
        b.advance(1.);
        ids.push(
            b.new_tab(
                &w,
                NewTab {
                    url: Some(format!("https://page-{i}.example/")),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap(),
        );
    }
    let planned = |p: &mut Pages, b: &Browser| {
        p.plan(b, false, &|_| true)
            .into_iter()
            .filter_map(|op| match op {
                PageOp::Create(spec) => Some(spec.tab_id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        planned(&mut pages, &b),
        [active, ids[0].clone(), ids[1].clone()]
    );
    assert!(pages.background_due().is_some());
    b.close_tab(&ids[2]);
    b.activate(&ids[6], Some(&w));
    assert_eq!(planned(&mut pages, &b), [ids[6].clone()]);
    pages.apply(
        &mut b,
        &ids[0],
        event(
            "navigation",
            json!({"url":"https://page-0.example/", "isLoading":false}),
        ),
        false,
    );
    assert_eq!(planned(&mut pages, &b), [ids[3].clone()]);
    pages.system.low_power = true;
    b.advance(20_001.);
    assert_eq!(planned(&mut pages, &b), [ids[4].clone()]);
    b.activate(&ids[4], Some(&w));
    assert_eq!(planned(&mut pages, &b), [ids[5].clone()]);
    assert!(pages.background_due().is_none());
    assert!(pages.window_of(&ids[2]).is_none());
}

#[test]
fn portal_status_applies_only_to_an_eligible_failure_until_retry() {
    use bay_runtime::pages::NetworkSignIn;
    let mut b = browser();
    let url = "https://reader.example/article";
    let (_, tab) = window(&mut b, url);
    let mut pages = Pages::default();
    let failure = |code: &str| event("loadError", json!({"url":url, "text":code}));
    let offline = failure("net::ERR_INTERNET_DISCONNECTED");
    pages.apply(&mut b, &tab, offline.clone(), false);
    assert!(!pages.facts_mut(&tab).network_status(false));
    assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::None);

    pages.apply(&mut b, &tab, offline.clone(), false);
    assert!(pages.facts_mut(&tab).network_status(true));
    assert!(
        !pages.facts_mut(&tab).network_status(true),
        "no duplicate prompt"
    );
    assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::Required);
    assert_eq!(b.tabs[&tab].url, url);

    for loading in [true, false] {
        let report = event("navigation", json!({"url":url, "isLoading":loading}));
        pages.apply(&mut b, &tab, report, false);
        assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::None);
    }
    assert_eq!(b.tabs[&tab].url, url);
    pages.apply(&mut b, &tab, offline, false);
    pages.apply(
        &mut b,
        &tab,
        failure("net::ERR_CERT_AUTHORITY_INVALID"),
        false,
    );
    assert!(!pages.facts_mut(&tab).network_status(true), "late OS reply");
    assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::None);
}

#[test]
fn portal_challenge_is_scoped_to_the_failed_http_document() {
    use bay_runtime::pages::NetworkSignIn;
    let mut b = browser();
    let url = "http://reader.example/article";
    let (_, tab) = window(&mut b, url);
    let mut pages = Pages::default();
    let report = |address: &str| {
        event(
            "navigation",
            json!({"url":address, "networkAuthentication":true}),
        )
    };
    pages.apply(&mut b, &tab, report(url), false);
    assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::Required);
    pages.apply(&mut b, &tab, report("https://reader.example/"), false);
    assert_eq!(pages.facts(&tab).network_sign_in, NetworkSignIn::None);
}

#[test]
fn alt_shift_click_opens_the_link_in_a_split_unless_turned_off() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    let split = |url: &str| event("splitLink", json!({ "url": url }));
    pages.apply(&mut b, &tab, split("https://b.example/"), false);
    let view = b.split_of(&tab).expect("a split").clone();
    assert_eq!(view.tab_ids.len(), 2);
    let side = view.tab_ids.iter().find(|id| **id != tab).unwrap();
    assert_eq!(b.tabs[side].destination(), "https://b.example/");

    let (_, other) = window(&mut b, "https://c.example/");
    b.update_settings([("optShiftClickOpensInGroup".into(), json!(false))]);
    let windows = b.windows.len();
    pages.apply(&mut b, &other, split("https://d.example/"), false);
    assert!(b.split_of(&other).is_none());
    assert_eq!(b.windows.len(), windows + 1);
}

fn open_behind(b: &mut Browser, w: &str, url: &str, adopt_id: Option<&str>) -> String {
    b.new_tab(
        w,
        NewTab {
            url: Some(url.into()),
            background: true,
            adopt_id: adopt_id.map(str::to_owned),
            ..Default::default()
        },
    )
    .unwrap()
}

/// Every page made as each one finishes loading, by tab.
fn load_all(pages: &mut Pages, b: &mut Browser) -> Vec<String> {
    let mut made = Vec::new();
    loop {
        let ops = pages.plan(b, false, &|_| true);
        let before = made.len();
        for op in ops {
            if let PageOp::Create(spec) = op {
                let loaded = event("navigation", json!({"url": spec.url, "isLoading": false}));
                pages.apply(b, &spec.tab_id, loaded, false);
                made.push(spec.tab_id);
            }
        }
        if made.len() == before {
            return made;
        }
    }
}

fn bookmark_folder(b: &mut Browser, links: usize) -> String {
    let space = b.space_order[0].clone();
    let folder = b.add_bookmark_folder(&space, "Links", None, None);
    for i in 0..links {
        b.add_bookmark(
            &space,
            &format!("https://page-{i}.example/"),
            &format!("Page {i}"),
            None,
            Some(&folder),
            None,
        );
    }
    folder
}

#[test]
fn blank_tabs_behind_have_no_page_until_shown_or_sent_somewhere() {
    let mut b = browser();
    let (w, shown) = window(&mut b, "https://a.example/");
    let blank: Vec<String> = (0..40)
        .map(|i| open_behind(&mut b, &w, ["", "about:blank"][i % 2], None))
        .collect();
    let mut pages = Pages::default();
    assert_eq!(load_all(&mut pages, &mut b), std::slice::from_ref(&shown));
    assert!(pages.background_due().is_none());

    b.navigate(&blank[0], "https://b.example/", true);
    b.navigate(&blank[1], "https://c.example/", true);
    assert_eq!(load_all(&mut pages, &mut b).len(), 2);

    // Shown, it's a page like any other, and keeps it behind.
    b.activate(&blank[3], Some(&w));
    assert_eq!(load_all(&mut pages, &mut b), [blank[3].clone()]);
    b.activate(&shown, Some(&w));
    assert!(pages.plan(&b, false, &|_| true).is_empty());
}

#[test]
fn a_blank_page_a_site_or_tool_made_is_adopted_behind() {
    let mut b = browser();
    let (w, _) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    load_all(&mut pages, &mut b);
    let popup = open_behind(&mut b, &w, "about:blank", Some("tab:7"));
    let ops = pages.plan(&b, false, &|_| true);
    let [PageOp::Create(spec)] = ops.as_slice() else {
        panic!("expected the adopted page, got {ops:?}");
    };
    assert_eq!(
        (&spec.tab_id, spec.adopt_id.as_deref()),
        (&popup, Some("tab:7"))
    );
}

#[test]
fn a_big_folder_loads_its_first_tabs_and_the_rest_when_opened() {
    let mut b = browser();
    let (w, _) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    load_all(&mut pages, &mut b);
    let folder = bookmark_folder(&mut b, 12);
    open_folder(&mut b, &folder, Some(&w), FolderMode::Tabs);

    let at = |b: &Browser, i: usize| {
        let url = format!("https://page-{i}.example/");
        b.tabs.values().find(|t| t.url == url).unwrap().clone()
    };
    let made = load_all(&mut pages, &mut b);
    let first: Vec<String> = (0..6).map(|i| at(&b, i).id).collect();
    assert_eq!(made, first, "the shown one and five behind it");
    for i in 6..12 {
        let t = at(&b, i);
        assert!(t.is_unloaded() && t.navigation.is_none());
        assert_eq!(t.title, format!("Page {i}"));
    }

    let ninth = at(&b, 9).id;
    b.activate(&ninth, Some(&w));
    assert_eq!(load_all(&mut pages, &mut b), std::slice::from_ref(&ninth));
    assert!(!b.tabs[&ninth].is_unloaded());
}

#[test]
fn a_small_folder_and_links_opened_one_by_one_all_load() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    load_all(&mut pages, &mut b);
    let folder = bookmark_folder(&mut b, 6);
    open_folder(&mut b, &folder, Some(&w), FolderMode::Tabs);
    assert_eq!(load_all(&mut pages, &mut b).len(), 6);

    for i in 0..20 {
        let link =
            json!({ "url": format!("https://link-{i}.example/"), "disposition": "background" });
        pages.apply(&mut b, &tab, event("openWindow", link), false);
    }
    assert_eq!(load_all(&mut pages, &mut b).len(), 20);
}

#[test]
fn many_links_from_another_app_are_one_batch() {
    let mut b = browser();
    window(&mut b, "https://a.example/");
    b.update_settings([("openLinksInLittleBay".to_owned(), json!(false))]);
    let mut pages = Pages::default();
    load_all(&mut pages, &mut b);
    let urls: Vec<String> = (0..12)
        .map(|i| format!("https://page-{i}.example/"))
        .collect();
    bay_runtime::little_bay::open_external(&mut b, &urls, None);
    assert_eq!(load_all(&mut pages, &mut b).len(), 6);
}

#[test]
fn a_tab_out_of_the_page_says_which_way() {
    for backwards in [false, true] {
        let event = event("tabOut", json!({ "backwards": backwards }));
        assert!(matches!(event, PageEvent::TabOut { backwards: to } if to == backwards));
    }
}

#[test]
fn navigation_requires_host_fields_but_accepts_crash_recovery_and_host_extensions() {
    let mut report = navigation_report();
    for key in report.as_object().unwrap().keys() {
        let mut incomplete = report.clone();
        incomplete.as_object_mut().unwrap().remove(key);
        assert!(
            PageEvent::parse("navigation", &incomplete).is_none(),
            "{key}"
        );
    }
    report["isLoading"] = json!(true);
    assert!(
        matches!(PageEvent::parse("navigation", &report), Some(PageEvent::Navigation(n)) if n.url.is_empty() && n.is_loading && n.theme_color.is_none())
    );
    report["committedUrl"] = json!("https://webkit.example/");
    report["themeColor"] = json!("#112233");
    assert!(
        matches!(PageEvent::parse("navigation", &report), Some(PageEvent::Navigation(n)) if n.committed_url == "https://webkit.example/" && n.theme_color.as_deref() == Some("#112233"))
    );
}

#[test]
fn invalid_reports_leave_navigation_and_native_ids_intact() {
    let mut b = browser();
    let (_, tab) = window(&mut b, "https://a.example/");
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let mut report = navigation_report();
    report["url"] = json!("https://a.example/next");
    report["isLoading"] = json!(true);
    report["documentEpoch"] = json!(2);
    report["audible"] = json!(false);
    pages.apply(
        &mut b,
        &tab,
        PageEvent::parse("navigation", &report).unwrap(),
        false,
    );
    for (browser, chrome) in [(-1001, 0), (7, 7), (4, 47)] {
        pages.apply(
            &mut b,
            &tab,
            event("ready", json!({"browserId":browser,"tabId":chrome})),
            false,
        );
        assert_eq!(pages.facts(&tab).browser_id, browser);
        assert_eq!(pages.facts(&tab).chrome_tab, chrome);
    }
    report["documentEpoch"] = json!("2");
    let mut reject = |name, data: serde_json::Value| {
        if let Some(event) = PageEvent::parse(name, &data) {
            pages.apply(&mut b, &tab, event, false);
            panic!("accepted {data}");
        }
    };
    reject("navigation", report);
    for data in [
        json!({"browserId":4}),
        json!({"tabId":47}),
        json!({"browserId":4.5,"tabId":47}),
        json!({"browserId":4,"tabId":47.5}),
        json!({"browserId":2147483648_i64,"tabId":47}),
        json!({"browserId":4,"tabId":u64::MAX}),
        json!({"browserId":0,"tabId":47}),
        json!({"browserId":4,"tabId":0}),
        json!({"browserId":-1001,"tabId":47}),
        json!({"browserId":4,"tabId":-1}),
    ] {
        reject("ready", data);
    }
    assert_eq!(b.tabs[&tab].url, "https://a.example/next");
    assert!(b.live[&tab].is_loading);
    assert_eq!(pages.facts(&tab).browser_id, 4);
    assert_eq!(pages.facts(&tab).chrome_tab, 47);
}

#[test]
fn a_failed_mount_retries_creation_on_navigation() {
    let mut b = browser();
    let (w, tab) = window(&mut b, "https://a.com");
    let mut pages = Pages::default();
    assert_eq!(created(&pages.plan(&b, false, &|_| true)).len(), 1);
    pages.mount_failed(&tab);
    assert_eq!(pages.window_of(&tab), None);
    b.navigate(&tab, "https://b.com", true);
    let ops = pages.plan(&b, false, &|_| true);
    assert_eq!(created(&ops), [(w, Some("https://b.com".into()))]);
}
