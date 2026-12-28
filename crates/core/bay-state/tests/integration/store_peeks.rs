//! Arc's Peek: a link from a pinned tab opened over its page in a card, in no
//! list until it's kept as a tab or put beside its opener in a split.

use crate::support;

use bay_state::Browser;
use bay_state::store::{CreateWindow, LivePatch, NewTab};
use serde_json::json;
use support::browser;

struct Setup {
    b: Browser,
    w: String,
    mail: String,
    a: String,
    tb: String,
}

/// A window with a favourite ("mail") and two tabs.
fn setup() -> Setup {
    let mut b = browser();
    b.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
    let w = b.create_window(CreateWindow {
        url: Some("https://mail.com".into()),
        ..Default::default()
    });
    let mail = b.active_tab_id(&w, None).unwrap();
    let open = |b: &mut Browser, url: &str| {
        b.new_tab(
            &w,
            NewTab {
                url: Some(url.into()),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let a = open(&mut b, "https://a.com");
    let tb = open(&mut b, "https://b.com");
    b.pin_tabs(std::slice::from_ref(&mail), true);
    b.activate(&mail, Some(&w));
    Setup { b, w, mail, a, tb }
}

#[test]
fn first_peek_labels_retire_on_visible_dismissal_or_promotion_only() {
    for action in ["close", "keep", "split"] {
        let Setup {
            mut b, w, mail, a, ..
        } = setup();
        let parked = b.open_peek(&a, "https://docs.com", None, None).unwrap();
        b.close_peek_tab(&parked);
        assert_eq!(b.settings.flag("peekActionsSeen"), Some(false));
        let original = b.tabs[&mail].clone();
        let child = b.open_peek(&mail, "https://docs.com", None, None).unwrap();
        match action {
            "close" => b.close_peek(&w),
            "keep" => {
                b.keep_peek(&w);
                b.activate(&mail, Some(&w));
            }
            _ => b.split_peek(&w),
        }
        assert_eq!(b.settings.flag("peekActionsSeen"), Some(true));
        assert_eq!(b.active_tab_id_ref(&w, None), Some(mail.as_str()));
        assert_eq!(b.tabs[&mail].navigation, original.navigation);
        assert_eq!(b.tabs.contains_key(&child), action != "close");
    }
}

#[test]
fn a_private_peek_leaves_first_use_intact() {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let parent = b.active_tab_id(&w, None).unwrap();
    b.open_peek(&parent, "https://docs.com", None, None)
        .unwrap();
    b.close_peek(&w);
    assert_eq!(b.settings.flag("peekActionsSeen"), Some(false));
}

fn route(b: &mut Browser, rule: serde_json::Value) {
    b.update_settings([("externalLinkRules".to_owned(), json!([rule]))]);
}

#[test]
fn a_link_from_a_favourite_or_a_pinned_row_opens_in_a_peek_and_one_from_a_tab_doesnt() {
    let Setup {
        mut b, mail, a, tb, ..
    } = setup();
    assert!(b.opens_in_peek(&mail, "https://news.com/story"));
    assert!(!b.opens_in_peek(&a, "https://news.com/story"));
    b.pin_rows(std::slice::from_ref(&tb), true);
    assert!(b.opens_in_peek(&tb, "https://news.com/story"));
    assert!(!b.opens_in_peek(&mail, "mailto:someone@example.com"));
    assert!(!b.opens_in_peek(&mail, "https://mail.com/inbox/2"));
    assert!(!b.opens_in_peek(&mail, "https://accounts.mail.com/login"));
    b.update_settings([("peekLinksFromPinnedTabs".to_owned(), json!(false))]);
    assert!(!b.opens_in_peek(&mail, "https://news.com/story"));
}

/// Whether a link to `to` opens in a peek from a pinned tab at `from`.
fn peeks(from: &str, to: &str) -> bool {
    let mut b = browser();
    let w = b.create_window(CreateWindow {
        url: Some(from.into()),
        ..Default::default()
    });
    let id = b.active_tab_id(&w, None).unwrap();
    b.tabs[&id].url = from.into();
    b.pin_tabs(std::slice::from_ref(&id), true);
    b.opens_in_peek(&id, to)
}

#[test]
fn two_github_pages_sites_are_different_sites_and_open_in_a_peek() {
    assert!(peeks(
        "https://one.github.io/",
        "https://two.github.io/blog"
    ));
    assert!(peeks("https://one.pages.dev/", "https://two.pages.dev/"));
    assert!(!peeks(
        "https://one.github.io/",
        "https://one.github.io/blog"
    ));
}

#[test]
fn subdomains_of_one_site_stay_in_the_tab() {
    assert!(!peeks(
        "https://mail.example.com/",
        "https://docs.example.com/a"
    ));
    assert!(!peeks(
        "https://www.example.co.uk/",
        "https://shop.example.co.uk/"
    ));
    assert!(peeks("https://one.co.uk/", "https://two.co.uk/"));
}

#[test]
fn ip_addresses_are_sites_of_their_own() {
    assert!(peeks("http://[2001:db8::1]/", "http://[2001:db8::2]/"));
    assert!(!peeks(
        "http://[2001:db8::1]/",
        "http://[2001:db8::1]:8080/a"
    ));
    assert!(peeks("http://192.168.1.4/", "http://10.0.1.4/"));
}

#[test]
fn a_user_name_and_a_port_dont_change_a_links_site() {
    assert!(!peeks(
        "https://mail.com/",
        "https://me@accounts.mail.com:8443/login"
    ));
    assert!(!peeks(
        "https://me:secret@mail.com:8443/",
        "https://mail.com/"
    ));
    assert!(peeks(
        "https://me@mail.com:8443/",
        "https://me@news.com:8443/"
    ));
}

#[test]
fn a_web_link_from_a_page_with_no_web_address_opens_in_a_peek() {
    assert!(peeks("file:///tmp/a.html", "https://news.com/"));
    assert!(peeks("bay://settings", "https://news.com/"));
    assert!(!peeks("https://news.com/", "file:///tmp/a.html"));
}

#[test]
fn a_peek_shows_only_while_its_opener_does_and_comes_back_with_it() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    let id = b.open_peek(&mail, "https://news.com", None, None).unwrap();
    b.activate(&a, Some(&w));
    assert_eq!(b.shown_peek(&w), None);
    b.activate(&mail, Some(&w));
    assert_eq!(b.shown_peek(&w).map(|p| &p.tab_id), Some(&id));
}

#[test]
fn activating_a_peeks_page_shows_its_opener_with_the_peek_over_it() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    let id = b.open_peek(&mail, "https://news.com", None, None).unwrap();
    b.activate(&id, None);
    assert_eq!(b.active_tab_id(&w, None).as_ref(), Some(&mail));
    assert_eq!(b.shown_peek(&w).map(|p| &p.tab_id), Some(&id));
    b.activate(&a, Some(&w));
    b.activate(&id, None);
    assert_eq!(b.active_tab_id(&w, None).as_ref(), Some(&mail));
    assert_eq!(b.shown_peek(&w).map(|p| &p.tab_id), Some(&id));
}

#[test]
fn open_as_tab_routes_a_peek_to_the_matching_space_and_its_existing_window() {
    let Setup { mut b, w, mail, .. } = setup();
    let work = b.create_space("Work", None, None, None, None);
    let target = b.create_window(CreateWindow {
        space_id: Some(work.clone()),
        url: Some("https://work.com".into()),
        ..Default::default()
    });
    b.set_focused_window(&w);
    route(
        &mut b,
        json!({ "id": "reports", "matchType": "contains", "pattern": "report=weekly", "destination": { "kind": "space", "spaceId": work } }),
    );
    let id = b
        .open_peek(
            &mail,
            "https://docs.com/report?report=weekly",
            Some("tab:7"),
            None,
        )
        .unwrap();
    assert_eq!(b.keep_peek(&w).as_ref(), Some(&target));
    assert!(!b.peeks.contains_key(&mail));
    assert_eq!(b.tabs[&id].space_id, work);
    assert_eq!(b.tabs[&id].window_id, target);
    assert_eq!(b.tabs[&id].peek_of, None);
    assert_eq!(
        b.tabs[&id].adopt_id, None,
        "a different profile cannot reuse the opener's page"
    );
    assert!(b.tabs[&id].navigation.is_some());
    assert_eq!(b.active_tab_id(&target, None).as_ref(), Some(&id));
    assert_eq!(b.active_tab_id(&w, None).as_ref(), Some(&mail));
}

#[test]
fn peek_routing_uses_its_current_url_first_match_priority_and_no_desktop_sender() {
    let Setup { mut b, w, mail, .. } = setup();
    let work = b.create_space("Work", None, None, None, None);
    b.update_settings([(
        "externalLinkRules".to_owned(),
        json!([
            { "id": "source", "pattern": "docs.com", "matchType": "contains", "sourceApp": "com.apple.mail", "destination": { "kind": "newWindow" } },
            { "id": "exact", "pattern": "https://docs.com/final#report", "matchType": "equals", "destination": { "kind": "space", "spaceId": work } },
            { "id": "fallback", "pattern": "docs.com", "matchType": "contains", "destination": { "kind": "newWindow" } },
        ]),
    )]);
    let id = b
        .open_peek(&mail, "https://docs.com/initial", None, None)
        .unwrap();
    b.navigated(
        &id,
        "https://docs.com/final#report",
        "Final report",
        LivePatch::default(),
    );
    let count = b.window_order.len();
    assert_eq!(b.keep_peek(&w).as_ref(), Some(&w));
    assert_eq!(b.tabs[&id].space_id, work);
    assert_eq!(b.window_order.len(), count);
}

#[test]
fn an_explicit_peek_split_stays_beside_its_opener_while_open_as_tab_honours_little_bay_and_new_windows()
 {
    for kind in ["littleBay", "newWindow", "mostRecentSpace"] {
        let Setup { mut b, w, mail, .. } = setup();
        route(
            &mut b,
            json!({ "id": "route", "matchType": "contains", "pattern": "news.com", "destination": { "kind": kind } }),
        );
        let id = b.open_peek(&mail, "https://news.com", None, None).unwrap();
        b.split_peek(&w);
        assert_eq!(
            b.split_of(&mail).map(|v| v.tab_ids.clone()),
            Some(vec![mail.clone(), id])
        );
        let next = b
            .open_peek(&mail, "https://news.com/story", None, None)
            .unwrap();
        let target = b.keep_peek(&w).unwrap();
        assert!(!b.peeks.contains_key(&mail));
        if kind == "mostRecentSpace" {
            assert_eq!(target, w);
            assert_eq!(b.tabs[&next].space_id, b.tabs[&mail].space_id);
        } else {
            assert_ne!(target, w);
            assert_eq!(b.windows[&target].is_small(), kind == "littleBay");
            assert_eq!(
                b.tabs[&b.active_tab_id(&target, None).unwrap()].url,
                "https://news.com/story"
            );
        }
        assert!(
            !b.closed_peeks.contains_key(&w),
            "opening is not recorded as closing the Peek"
        );
    }
}

#[test]
fn private_peeks_never_route_into_regular_spaces() {
    let Setup { mut b, .. } = setup();
    let w = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://private.com".into()),
        ..Default::default()
    });
    let from = b.active_tab_id(&w, None).unwrap();
    route(
        &mut b,
        json!({ "id": "route", "pattern": "news.com", "matchType": "contains", "destination": { "kind": "space", "spaceId": "default" } }),
    );
    let id = b
        .open_peek(&from, "https://news.com/private", None, None)
        .unwrap();
    assert_eq!(b.keep_peek(&w).as_ref(), Some(&w));
    assert_eq!(b.tabs[&id].space_id, b.windows[&w].space_id);
}

#[test]
fn routing_a_peek_to_little_bay_transfers_the_same_live_page() {
    let Setup { mut b, w, mail, .. } = setup();
    route(
        &mut b,
        json!({ "id": "route", "matchType": "contains", "pattern": "news.com", "destination": { "kind": "littleBay" } }),
    );
    let id = b
        .open_peek(&mail, "https://news.com/post-result", None, None)
        .unwrap();
    b.update_live(
        &id,
        LivePatch {
            progress: Some(0.4),
            ..Default::default()
        },
    );
    let live = b.live[&id].clone();
    let target = b.keep_peek(&w).unwrap();
    assert_eq!(b.active_tab_id(&target, None).as_ref(), Some(&id));
    assert_eq!(b.tabs[&id].window_id, target);
    assert_eq!(
        b.tabs[&id].navigation.as_ref().map(|n| n.url.as_str()),
        Some("https://news.com/post-result")
    );
    assert_eq!(b.live[&id], live);
    assert!(b.windows[&target].is_small());
    assert_eq!(b.active_tab_id(&w, None).as_ref(), Some(&mail));
    assert!(!b.list_ids("default").contains(&id));
}

#[test]
fn little_bay_cannot_adopt_pinned_pages_multiple_tabs_or_another_profile() {
    let Setup {
        mut b,
        w,
        mail,
        a,
        tb,
    } = setup();
    let small = |tab_ids: Vec<String>, space_id: Option<String>| CreateWindow {
        small: true,
        tab_ids,
        space_id,
        ..Default::default()
    };
    let pinned = b.create_window(small(vec![mail.clone()], None));
    assert_eq!(b.tabs[&mail].window_id, w);
    assert_ne!(b.active_tab_id(&pinned, None).as_ref(), Some(&mail));
    let multiple = b.create_window(small(vec![a.clone(), tb.clone()], None));
    assert_eq!(b.tabs[&a].window_id, w);
    assert_eq!(b.tabs[&tb].window_id, w);
    assert!(
        !b.active_tab_id(&multiple, None)
            .is_some_and(|t| t == a || t == tb)
    );
    let work = b.create_space("Work", None, None, None, None);
    let other = b.create_window(small(vec![a.clone()], Some(work)));
    assert_eq!(b.tabs[&a].space_id, "default");
    assert_eq!(b.tabs[&a].window_id, w);
    assert_ne!(b.active_tab_id(&other, None).as_ref(), Some(&a));
}

#[test]
fn independent_parent_previews_survive_switches_and_only_the_closed_parents_child_goes() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    let first = b
        .open_peek(&mail, "https://one.test", None, Some((5., 17.)))
        .unwrap();
    b.activate(&a, Some(&w));
    let second = b
        .open_peek(&a, "https://two.test", None, Some((9., 24.)))
        .unwrap();
    for _ in 0..2 {
        b.activate(&mail, Some(&w));
        assert_eq!(b.shown_peek(&w).unwrap().tab_id, first);
        assert_eq!(b.shown_peek(&w).unwrap().at, Some((5., 17.)));
        assert!(b.parked_peek(&second));
        assert!(!b.parked_peek(&first));
        b.activate(&a, Some(&w));
        assert_eq!(b.shown_peek(&w).unwrap().tab_id, second);
        assert_eq!(b.shown_peek(&w).unwrap().at, Some((9., 24.)));
    }
    b.close_tab(&mail);
    assert!(!b.tabs.contains_key(&first) && !b.peeks.contains_key(&mail));
    assert_eq!(b.shown_peek(&w).unwrap().tab_id, second);
    b.record_sidebar_edit(Some(&w), |b| b.close_tab(&a));
    assert!(b.peeks.is_empty() && !b.tabs.contains_key(&second));
    b.undo_sidebar_edit(&w);
    assert!(b.tabs.contains_key(&a));
    assert!(b.peeks.is_empty() && !b.tabs.contains_key(&second));
}

#[test]
fn a_preview_follows_its_parent_to_another_window_and_releases_on_window_close() {
    let Setup { mut b, w, a, .. } = setup();
    b.activate(&a, Some(&w));
    let peek = b.open_peek(&a, "https://one.test", None, None).unwrap();
    let target = b
        .move_tabs_to_window(std::slice::from_ref(&a), None)
        .unwrap();
    assert_eq!(b.tabs[&peek].window_id, target);
    assert_eq!(b.shown_peek(&target).unwrap().tab_id, peek);
    assert!(b.shown_peek(&w).is_none());
    b.close_window(&target);
    assert!(!b.tabs.contains_key(&peek));
    assert!(b.peeks.is_empty());
}

#[test]
fn replacing_or_keeping_a_preview_does_not_replace_another_parents_preview() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    let first = b.open_peek(&mail, "https://one.test", None, None).unwrap();
    let replaced = b.open_peek(&mail, "https://new.test", None, None).unwrap();
    assert!(!b.tabs.contains_key(&first));
    assert!(
        b.open_peek(&replaced, "https://nested.test", None, None)
            .is_none()
    );
    b.activate(&a, Some(&w));
    let second = b.open_peek(&a, "https://two.test", None, None).unwrap();
    b.keep_peek(&w);
    assert_eq!(b.active_tab_id(&w, None).unwrap(), second);
    b.activate(&mail, Some(&w));
    assert_eq!(b.shown_peek(&w).unwrap().tab_id, replaced);
    b.close_peek(&w);
    assert!(b.tabs.contains_key(&second));
    assert!(b.peeks.is_empty());
}

#[test]
fn a_delayed_dismissal_only_releases_the_original_child() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    let first = b.open_peek(&mail, "https://one.test", None, None).unwrap();
    b.activate(&a, Some(&w));
    let second = b.open_peek(&a, "https://two.test", None, None).unwrap();
    b.close_peek_tab(&first);
    assert!(!b.tabs.contains_key(&first));
    assert_eq!(b.shown_peek(&w).unwrap().tab_id, second);
    b.keep_peek(&w);
    b.close_peek_tab(&second);
    assert!(b.tabs.contains_key(&second));
}

#[test]
fn a_parent_moved_to_a_different_profile_releases_its_preview() {
    let Setup { mut b, w, a, .. } = setup();
    b.activate(&a, Some(&w));
    let child = b.open_peek(&a, "https://one.test", None, None).unwrap();
    let work = b.create_space("Work", None, None, None, None);
    b.move_tab_to_space(&a, &work, None);
    assert_eq!(b.tabs[&a].space_id, work);
    assert!(b.peeks.is_empty() && !b.tabs.contains_key(&child));
}

#[test]
fn find_follows_only_the_visible_document_and_preserves_the_parent_match() {
    let Setup {
        mut b, w, mail, a, ..
    } = setup();
    b.set_find(&mail, |f| {
        f.open = true;
        f.query = "parent".into();
        f.count = Some(5);
        f.active = 3;
    });
    let saved = b.find[&mail].clone();
    let child = b
        .open_peek(&mail, "https://example.org", None, None)
        .unwrap();
    assert_eq!(b.find_target(&w, false), Some(child.as_str()));
    assert_eq!(b.find_target(&w, true), Some(mail.as_str()));
    b.set_find(&child, |f| {
        f.query = "child".into();
        f.open = true;
    });
    b.activate(&a, Some(&w));
    assert_eq!(b.find_target(&w, false), Some(a.as_str()));
    b.activate(&mail, Some(&w));
    assert_eq!(b.find_target(&w, false), Some(child.as_str()));
    b.close_peek(&w);
    assert_eq!(b.find_target(&w, false), Some(mail.as_str()));
    assert_eq!(b.find[&mail], saved);
    assert!(!b.find.contains_key(&child));
    let kept = b
        .open_peek(&mail, "https://example.org", None, None)
        .unwrap();
    b.keep_peek(&w);
    assert_eq!(b.find_target(&w, false), Some(kept.as_str()));
}
