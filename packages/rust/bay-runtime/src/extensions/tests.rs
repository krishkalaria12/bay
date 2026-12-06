//! Ported from extensions.test.mjs, geometry.test.mjs, privateWindows.test.mjs and service.test.mjs.

use super::search_engines::{apply, extension_engines_from_chrome};
use super::service::{self, FIRST_RECONCILE_MS, RECONCILE_MS, Service};
use super::side_panels::{PanelContext, SidePanels};
use super::tabs::{TabRoute, TabsRequest, route};
use super::*;
use bay_state::store::CreateWindow;
use serde_json::json;

fn ext(id: &str) -> Extension {
    Extension {
        id: id.into(),
        name: id.to_uppercase(),
        enabled: true,
        side_panel: Some("panel.html".into()),
        ..Default::default()
    }
}

/// A store with a normal and a private window.
fn windows() -> (Browser, String, String) {
    let mut b = Browser::new(bay_state::store::resolve_typed);
    let normal = b.create_window(CreateWindow {
        url: Some("https://normal.example".into()),
        ..Default::default()
    });
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://private.example".into()),
        ..Default::default()
    });
    (b, normal, private)
}

fn lists(list: Vec<Extension>) -> Lists {
    Lists::from([(String::new(), list)])
}

// MARK: geometry.test.mjs

#[test]
fn popups_from_lower_tiles_stay_within_the_window() {
    let window = (900., 640.);
    let p = popup_geometry(
        Anchor {
            x: 220.,
            y: 180.,
            width: 52.,
            height: 40.,
        },
        (350., 450.),
        window,
    );
    assert!(p.top + p.height <= window.1 - 8.);
    assert!(p.top >= 8.);
    assert_eq!(p.height, 451.);
}

#[test]
fn oversized_popups_fit_narrow_windows() {
    let p = popup_geometry(
        Anchor {
            x: 240.,
            y: 300.,
            width: 52.,
            height: 40.,
        },
        (800., 600.),
        (320., 400.),
    );
    assert_eq!((p.width, p.height, p.left, p.top), (304., 384., 8., 8.));
}

#[test]
fn toolbar_popups_keep_their_anchor_when_they_fit() {
    let p = popup_geometry(
        Anchor {
            x: 1100.,
            y: 10.,
            width: 28.,
            height: 28.,
        },
        (300., 400.),
        (1280., 800.),
    );
    assert_eq!(
        p,
        PopupFrame {
            width: 301.,
            height: 401.,
            left: 827.,
            top: 44.
        }
    );
    assert_eq!(popup_size(2000., 3.), (800., 25.));
    assert_eq!(
        parse_measure(r#""{\"w\":320,\"h\":90}""#),
        Some((320., 90.))
    );
}

// MARK: privateWindows.test.mjs

#[test]
fn private_windows_show_allowed_split_and_spanning_extensions_only() {
    let (b, normal, private) = windows();
    let all = lists(vec![
        ext("off"),
        Extension {
            incognito: true,
            ..ext("spanning")
        },
        Extension {
            incognito: true,
            incognito_split: true,
            ..ext("split")
        },
        Extension {
            incognito: true,
            enabled: false,
            ..ext("disabled")
        },
    ]);
    assert_eq!(extension_profile(&b, Some(&private)), "");
    assert!(page_profile(&b, &private).starts_with("incognito"));
    let ids = |w: &str| {
        window_extensions(&all, &b, w)
            .iter()
            .map(|x| x.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&normal), ["off", "spanning", "split"]);
    assert_eq!(ids(&private), ["spanning", "split"]);
    assert!(shown_in(&all, &b, &private, "off").is_none());
    // Revoking the permission removes the action at once.
    let revoked = lists(vec![ext("spanning")]);
    assert!(shown_in(&revoked, &b, &private, "spanning").is_none());
}

#[test]
fn a_permitted_spanning_extension_opens_its_panel_in_a_private_window() {
    let (b, _, private) = windows();
    let all = lists(vec![Extension {
        incognito: true,
        ..ext("spanning")
    }]);
    let mut panels = SidePanels::default();
    let shown = shown_in(&all, &b, &private, "spanning");
    assert!(panels.open(&private, "spanning", shown.is_some()));
    panels.sync(
        &private,
        PanelContext {
            browser_id: 1,
            private: true,
            profile: extension_profile(&b, Some(&private)),
            page_profile: page_profile(&b, &private),
            shown,
        },
        |_, _| Some("chrome-extension://spanning/panel.html".into()),
    );
    let panel = panels.shown(&private).unwrap();
    assert_eq!(panel.extension_id, "spanning");
    assert!(panel.page_profile.starts_with("incognito"));
}

#[test]
fn a_panel_after_private_access_is_revoked_stays_closed() {
    let (b, _, private) = windows();
    let mut panels = SidePanels::default();
    assert!(panels.open(&private, "spanning", true));
    let revoked = lists(vec![ext("spanning")]);
    panels.sync(
        &private,
        PanelContext {
            browser_id: 1,
            private: true,
            profile: String::new(),
            page_profile: page_profile(&b, &private),
            shown: shown_in(&revoked, &b, &private, "spanning"),
        },
        |_, _| Some("chrome-extension://spanning/panel.html".into()),
    );
    assert!(panels.shown(&private).is_none());
    assert!(panels.wanted().is_empty());
}

// MARK: extensions.test.mjs (side panels)

fn context(browser_id: i64, shown: Option<&Extension>) -> PanelContext<'_> {
    PanelContext {
        browser_id,
        private: false,
        profile: String::new(),
        page_profile: String::new(),
        shown,
    }
}

#[test]
fn a_tab_switch_shows_the_tabs_own_panel() {
    let e = ext("ext");
    let mut panels = SidePanels::default();
    let url = |browser: i64, _: &str| Some(format!("chrome-extension://ext/{browser}.html"));
    panels.open("w", "ext", true);
    panels.sync("w", context(1, Some(&e)), url);
    assert_eq!(
        panels.shown("w").unwrap().url,
        "chrome-extension://ext/1.html"
    );
    panels.sync("w", context(2, Some(&e)), url);
    panels.sync("w", context(1, Some(&e)), url);
    assert_eq!(
        panels.shown("w").unwrap().url,
        "chrome-extension://ext/1.html"
    );
    // A tab whose page isn't there yet keeps the panel.
    assert!(!panels.sync("w", context(0, Some(&e)), |_, _| None));
    assert!(panels.shown("w").is_some());
    // A tab the extension has no panel for closes it.
    panels.sync("w", context(3, Some(&e)), |_, _| None);
    assert!(panels.shown("w").is_none());
}

#[test]
fn a_second_click_on_the_panel_button_closes_it() {
    let e = ext("ext");
    let mut panels = SidePanels::default();
    assert!(panels.toggle("w", "ext", true));
    panels.sync("w", context(1, Some(&e)), |_, _| Some("u".into()));
    assert!(!panels.toggle("w", "ext", true));
    assert!(panels.shown("w").is_none());
    assert!(panels.wanted().is_empty());
}

#[test]
fn closing_another_extensions_panel_leaves_it() {
    let e = ext("ext");
    let mut panels = SidePanels::default();
    panels.open("w", "ext", true);
    panels.sync("w", context(1, Some(&e)), |_, _| Some("u".into()));
    assert!(!panels.close("w", Some("other")));
    assert!(panels.close_of("ext"));
    assert!(panels.shown("w").is_none());
    // A window without a tab gets the manifest's page.
    panels.open("w", "ext", true);
    panels.sync("w", context(0, Some(&e)), |_, _| None);
    assert_eq!(
        panels.shown("w").unwrap().url,
        "chrome-extension://ext/panel.html"
    );
    // Not shown in the window: nothing opens.
    assert!(!panels.open("v", "ext", false));
}

// MARK: Toolbar

#[test]
fn toolbar_buttons_badges_and_actions() {
    let pinned = Extension {
        pinned: true,
        has_action: Some(true),
        action_title: Some("Fixture".into()),
        action_icon: Some("data:image/png;base64,AA".into()),
        ..ext("a")
    };
    let loose = Extension {
        has_action: Some(false),
        ..ext("b")
    };
    let shown = vec![&pinned, &loose];
    let (on_bar, overflow) = toolbar_extensions(&shown);
    assert_eq!(on_bar.len(), 1);
    assert!(overflow);
    assert_eq!(toolbar_width(2), 62.);
    assert_eq!(toolbar_width(0), 0.);
    assert_eq!(action_ids(&shown, None), ["a"]);
    assert_eq!(action_ids(&shown, Some("b")), ["a"]);

    let look = button_look(&pinned, None);
    assert_eq!(look.title, "Fixture");
    assert!(look.badge.is_none() && !look.dimmed);
    let states = parse_action_states(&json!({"a": {"badgeText": "12345", "badgeColor": "#000000",
        "badgeTextColor": "", "title": "Tab title", "popup": "chrome-extension://a/p.html",
        "enabled": false, "icon": ""}}));
    let look = button_look(&pinned, states.get("a"));
    assert_eq!(look.title, "Tab title");
    assert_eq!(look.icon.as_deref(), Some("data:image/png;base64,AA"));
    let badge = look.badge.unwrap();
    assert_eq!(
        (badge.text.as_str(), badge.fill.as_str()),
        ("1234", "#5F6368")
    );
    assert_eq!(badge.text_color, "#FFFFFF");
    assert!(look.dimmed);
    assert_eq!(contrast_text("#FFD60A"), "#000000");
    assert_eq!(badge_fill(Some("#D93025")), "#D93025");

    // Until the tab's states come, the button keeps what it showed.
    let held = ActionState::default();
    assert_eq!(shown_state(None, Some(&held), "a"), Some(&held));
    assert_eq!(
        shown_state(Some(&states), Some(&held), "a"),
        states.get("a")
    );
}

#[test]
fn activating_an_action() {
    let e = Extension {
        popup: Some("/popup.html".into()),
        ..ext("a")
    };
    assert_eq!(before_action(true, &e, true), Some(Activation::ClosePopup));
    let off = Extension {
        enabled: false,
        ..e.clone()
    };
    assert_eq!(before_action(false, &off, true), Some(Activation::Menu));
    assert_eq!(before_action(false, &e, false), Some(Activation::Nothing));
    assert_eq!(before_action(false, &e, true), None);
    assert!(needs_state(Some("popup"), None, 4));
    assert!(!needs_state(Some("popup"), None, 0));
    let state = ActionState {
        popup: "chrome-extension://a/tab.html".into(),
        ..Default::default()
    };
    assert_eq!(
        after_action(Some("popup"), Some(&state), &e, true),
        Activation::Popup("chrome-extension://a/tab.html".into())
    );
    assert_eq!(
        after_action(Some("popup"), None, &e, true),
        Activation::Popup("chrome-extension://a/popup.html".into())
    );
    assert_eq!(
        after_action(Some("none"), None, &e, true),
        Activation::Nothing
    );
    assert_eq!(
        after_action(Some("sidePanel"), None, &e, true),
        Activation::ToggleSidePanel
    );
    assert_eq!(
        after_action(Some("popup"), None, &e, false),
        Activation::Nothing
    );
    let bare = ext("b");
    assert_eq!(after_action(None, None, &bare, true), Activation::Menu);
    assert_eq!(
        after_action(Some("popup"), Some(&ActionState::default()), &bare, true),
        Activation::Nothing
    );
}

#[test]
fn menus() {
    let e = Extension {
        pinned: true,
        options_url: Some("chrome-extension://a/options.html".into()),
        may_modify: true,
        ..ext("a")
    };
    let titles = |lines: &[MenuLine]| {
        lines
            .iter()
            .map(|l| match l {
                MenuLine::Item { title, .. } => title.clone(),
                MenuLine::Separator => "-".into(),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&extension_menu(&e, true)),
        [
            "A",
            "-",
            "Options",
            "Close Side Panel",
            "Unpin",
            "Turn Off",
            "-",
            "Remove Extension…",
            "Manage Extensions…"
        ]
    );
    let off = Extension {
        enabled: false,
        pinned: false,
        ..e.clone()
    };
    assert_eq!(
        titles(&extension_menu(&off, false)),
        [
            "A",
            "-",
            "Options",
            "Pin",
            "Turn On",
            "-",
            "Remove Extension…",
            "Manage Extensions…"
        ]
    );
    assert_eq!(
        titles(&overflow_menu(&[&e])),
        [
            "A",
            "-",
            "Pin Extensions…",
            "Manage Extensions…",
            "Add Extension…"
        ]
    );
    assert_eq!(
        titles(&overflow_menu(&[])),
        ["Pin Extensions…", "Manage Extensions…", "Add Extension…"]
    );
    assert_eq!(menu_bar_items(&[&e])[0].0, "a");
}

#[test]
fn installing() {
    let id = "abcdefghijklmnopabcdefghijklmnop";
    assert_eq!(web_store_extension_id(id).as_deref(), Some(id));
    assert_eq!(
        web_store_extension_id(&format!(
            "https://chromewebstore.google.com/detail/dark/{id}"
        ))
        .as_deref(),
        Some(id)
    );
    assert_eq!(
        web_store_extension_id(&format!("https://chrome.google.com/webstore/detail/{id}"))
            .as_deref(),
        Some(id)
    );
    assert!(
        web_store_extension_id("https://example.com/abcdefghijklmnopabcdefghijklmnop").is_none()
    );
    assert_eq!(install_words(Some("re-enable"), "X").1, "Turn On");
    assert_eq!(install_words(None, "X").0, "Add “X”?");
    let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        permission_warnings(&p(&["tabs", "storage"]), &p(&["https://*.example.com/*"])),
        [
            "Read and change your data on all example.com sites",
            "Read your browsing history"
        ]
    );
    assert_eq!(
        permission_warnings(
            &p(&["clipboardRead", "clipboardWrite"]),
            &p(&["<all_urls>"])
        ),
        [
            "Read and change all your data on all websites",
            "Read and modify data you copy and paste"
        ]
    );
    assert!(permission_warnings(&[], &[]).is_empty());
    assert_eq!(middle_ellipsis("/short", 8), "/short");
    assert_eq!(middle_ellipsis("/a/long/é/path", 9), "/a/l…path");
}

// MARK: service.test.mjs

fn listed(names: &[(&str, bool)]) -> Vec<Extension> {
    names
        .iter()
        .map(|(id, enabled)| Extension {
            enabled: *enabled,
            ..ext(id)
        })
        .collect()
}

#[test]
fn the_open_profiles_are_read_once() {
    let (b, _, _) = windows();
    let mut s = Service::default();
    assert_eq!(s.profiles_to_read(&b), [""]);
    assert!(s.profiles_to_read(&b).is_empty());
    s.stop();
    assert_eq!(s.profiles_to_read(&b), [""], "read afresh after a restart");
}

#[test]
fn a_change_reconciles_the_search_engines_once() {
    let mut s = Service::default();
    let list = listed(&[("a", true)]);
    s.listed("", None, &list, true, 0.);
    // A change that comes while a reconciliation waits is folded into it.
    s.listed("", Some(&list), &list, true, 100.);
    assert!(s.due(FIRST_RECONCILE_MS - 1.).reconcile.is_empty());
    assert_eq!(s.due(FIRST_RECONCILE_MS).reconcile, [""]);
    assert!(s.due(10_000.).reconcile.is_empty());
    s.reconciled("");
    // The same list again: nothing to reconcile; a profile reconciled before waits less.
    s.listed("", Some(&list), &list, false, 10_000.);
    assert!(s.due(20_000.).reconcile.is_empty());
    let toggled = listed(&[("a", false)]);
    s.listed("", Some(&list), &toggled, false, 20_000.);
    assert_eq!(s.due(20_000. + RECONCILE_MS).reconcile, [""]);
}

#[test]
fn two_profiles_never_mix() {
    let mut s = Service::default();
    s.listed("p1", None, &listed(&[("a", true)]), false, 0.);
    s.reconciled("p2");
    s.listed("p2", None, &listed(&[("b", true)]), false, 0.);
    let due = s.due(RECONCILE_MS);
    assert_eq!(due.reconcile, ["p2"]);
    assert_eq!(s.due(FIRST_RECONCILE_MS).reconcile, ["p1"]);
}

#[test]
fn an_accepted_install_is_read_after_a_moment_and_once_more_later() {
    let mut s = Service::default();
    s.after_install("", 0.);
    assert!(s.due(1499.).refresh.is_empty());
    assert_eq!(s.due(1500.).refresh, [""]);
    assert!(s.due(4999.).refresh.is_empty());
    assert_eq!(s.due(5000.).refresh, [""]);
}

#[test]
fn the_clock_sleeps_until_the_next_read_or_poll() {
    let mut s = Service::default();
    assert_eq!(s.next_due(), None);
    assert_eq!(service::next_wake(s.next_due(), false, 0.), None);
    s.after_install("", 100.);
    s.listed("", None, &listed(&[("a", true)]), false, 0.);
    assert_eq!(s.next_due(), Some(1600.));
    assert_eq!(service::next_wake(None, true, 1000.), Some(2500.));
    assert_eq!(service::next_wake(Some(1600.), true, 1000.), Some(1600.));
    let _ = s.due(1600.);
    assert_eq!(s.next_due(), Some(FIRST_RECONCILE_MS));
    let _ = s.due(10_000.);
    assert_eq!(s.next_due(), None);
}

#[test]
fn a_question_is_answered_once() {
    let mut s = Service::default();
    assert!(s.answer("r1"));
    assert!(!s.answer("r1"), "a refusal is not asked again");
    assert!(s.report("list:"));
    assert!(!s.report("list:"), "a failure is reported once");
}

#[test]
fn search_engines_from_chrome() {
    let list = json!({"engines": [
        {"name": "", "keyword": "fx", "url": "https://fx.example/?q=%s&x={inputEncoding}", "suggestionsUrl": "",
         "default": true, "isOmniboxExtension": false, "extension": {"id": "e1", "name": "Fixture"}},
        {"name": "Dup", "keyword": "d", "url": "https://dup/?q=%s", "extension": {"id": "e1", "name": "Fixture"}},
        {"name": "Omni", "keyword": "o", "url": "https://o/?q=%s", "isOmniboxExtension": true, "extension": {"id": "e2"}},
        {"name": "Google", "keyword": "g", "url": "https://google.com/?q=%s"}
    ]});
    let engines = extension_engines_from_chrome("p", &list);
    assert_eq!(
        engines,
        [
            json!({"profile": "p", "extensionId": "e1", "extensionName": "Fixture", "name": "Fixture", "keyword": "fx",
            "url": "https://fx.example/?q=%s&x=", "isDefault": true})
        ]
    );
    let other = json!({"profile": "q", "extensionId": "x"});
    let next = apply(std::slice::from_ref(&other), "p", engines.clone()).unwrap();
    assert_eq!(next.len(), 2);
    assert!(
        apply(&next, "p", engines).is_none(),
        "the same list changes nothing"
    );
    assert_eq!(apply(&next, "p", Vec::new()).unwrap(), [other]);
}

// MARK: bridge.ts openRequestedTab

#[test]
fn a_tab_an_extension_opened_goes_to_a_window_of_its_profile() {
    let (b, normal, private) = windows();
    let request = |adopt: Option<&str>, window: Option<&str>| TabsRequest {
        url: "https://opened.example".into(),
        profile: String::new(),
        window: window.map(str::to_owned),
        active: Some(false),
        adopt_id: adopt.map(str::to_owned),
    };
    match route(&b, &request(None, Some(&private))) {
        TabRoute::NewTab {
            window_id,
            background,
            adopt_id: None,
            ..
        } => {
            assert_eq!(window_id, private);
            assert!(background);
        }
        other => panic!("{other:?}"),
    }
    match route(&b, &request(Some("tab:1"), Some(&private))) {
        TabRoute::AdoptInWindow {
            adopt_id,
            background,
            ..
        } => {
            assert_eq!(adopt_id, "tab:1");
            assert!(background, "an unfocused adopted window stays behind");
        }
        other => panic!("{other:?}"),
    }
    match route(&b, &request(Some("tab:1"), None)) {
        TabRoute::NewTab {
            window_id,
            adopt_id: Some(_),
            space_id: Some(_),
            ..
        } => assert_eq!(window_id, normal),
        other => panic!("{other:?}"),
    }
    assert_eq!(route(&b, &TabsRequest::default()), TabRoute::None);
}

#[test]
fn unfocused_extension_windows_and_background_polling_keep_focus_and_cpu_quiet() {
    let b = bay_state::Browser::new(bay_state::store::resolve_typed);
    let request = TabsRequest {
        url: "https://opened.example".into(),
        active: Some(false),
        ..Default::default()
    };
    assert_eq!(
        route(&b, &request),
        TabRoute::Window {
            url: request.url.clone(),
            background: true
        }
    );
    assert!(!super::service::actions_due(false, 0., 20_000.));
    assert!(super::service::actions_due(true, 0., 20_000.));
    assert!(!super::service::actions_due(true, 19_000., 20_000.));
}

#[test]
fn a_link_from_a_popup_opens_in_its_window() {
    use super::tabs::{open_from_extension_page, page_space_id};
    let (mut b, normal, _) = windows();
    let space = b.windows[&normal].space_id.clone();
    assert_eq!(page_space_id(&b, &normal, ""), space);
    let tabs = b.tabs.len();
    let request = |disposition: &str| crate::pages::OpenRequest {
        url: "https://linked.example".into(),
        disposition: disposition.into(),
        ..Default::default()
    };
    assert!(!open_from_extension_page(
        &mut b,
        &normal,
        "",
        &request("background")
    ));
    assert_eq!(b.tabs.len(), tabs + 1);
    assert!(open_from_extension_page(
        &mut b,
        &normal,
        "",
        &request("foreground")
    ));
    assert_eq!(b.tabs.len(), tabs + 2);
    let windows = b.windows.len();
    assert!(open_from_extension_page(
        &mut b,
        &normal,
        "",
        &request("window")
    ));
    assert_eq!(b.windows.len(), windows + 1);
    assert!(!open_from_extension_page(
        &mut b,
        &normal,
        "",
        &request("current")
    ));
}

#[test]
fn a_panels_edge_stretches_past_its_range_and_settles_in_it() {
    assert_eq!(drag_width(400.), 400.);
    assert!(drag_width(700.) > SIDE_PANEL_MAX_WIDTH && drag_width(5000.) <= 636.);
    assert!(drag_width(100.) < SIDE_PANEL_MIN_WIDTH && drag_width(-5000.) >= 284.);
    assert_eq!(settled_width(drag_width(700.)), 600.);
    assert_eq!(side_panel_room(360., 1., 7.), 366.);
    assert_eq!(side_panel_room(360., 0., 7.), 0.);
}

// MARK: bridge.ts startWebStoreIntegration

#[test]
fn the_store_script_waits_once_in_each_loaded_store_page() {
    use super::web_store::{StorePages, removed_id};
    let mut b = Browser::new(bay_state::store::resolve_typed);
    let w = b.create_window(CreateWindow {
        url: Some("https://chromewebstore.google.com/detail/a".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&w, None).unwrap();
    let loading = |b: &mut Browser, is_loading: bool| {
        b.update_live(
            &tab,
            bay_state::store::LivePatch {
                is_loading: Some(is_loading),
                ..Default::default()
            },
        )
    };
    let mut pages = StorePages::default();
    loading(&mut b, true);
    assert!(pages.follow(&b).is_empty(), "not while it loads");
    loading(&mut b, false);
    assert_eq!(pages.follow(&b), [tab.as_str()]);
    assert!(pages.follow(&b).is_empty(), "it waits already");
    assert!(pages.answered(&tab));
    assert_eq!(pages.follow(&b), [tab.as_str()], "and waits for the next");
    loading(&mut b, true);
    pages.follow(&b);
    assert!(!pages.answered(&tab), "a reload's late answer is dropped");

    let id = "abcdefghijklmnopabcdefghijklmnop";
    assert_eq!(removed_id(Some(&format!("\"{id}\""))).as_deref(), Some(id));
    assert!(removed_id(Some("\"x\"")).is_none() && removed_id(None).is_none());
}

#[test]
fn a_side_panel_grab_unstretches_and_settles_without_jumping() {
    let displayed = drag_width(700.);
    assert!((drag_width(unstretch_width(displayed)) - displayed).abs() < 0.001);
    assert!((unstretch_width(displayed) - 700.).abs() < 0.001);
    assert_eq!(side_panel_settle(displayed, 600., 0.), displayed);
    assert!(side_panel_settle(displayed, 600., 0.200) < 600.);
    assert_eq!(side_panel_settle(displayed, 600., 0.260), 600.);
}
