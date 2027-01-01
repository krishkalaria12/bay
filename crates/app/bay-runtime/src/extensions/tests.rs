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
    let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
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
fn a_loading_tab_cannot_keep_a_panel_from_another_profile_or_revoked_extension() {
    let e = ext("ext");
    for revoked in [false, true] {
        let mut panels = SidePanels::default();
        panels.open("w", "ext", true);
        panels.sync("w", context(1, Some(&e)), |_, _| {
            Some("chrome-extension://ext/private.html".into())
        });
        let mut next = context(0, (!revoked).then_some(&e));
        next.profile = "other-profile".into();
        next.page_profile = "other-profile".into();
        assert!(panels.sync("w", next, |_, _| None));
        assert!(
            panels
                .shown("w")
                .is_none_or(|p| p.profile == "other-profile" && p.page_profile == "other-profile")
        );
        if revoked {
            assert!(panels.shown("w").is_none());
        }
    }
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
fn opening_extension_tabs_preserves_background_selection_and_uses_the_store_profile() {
    let (mut b, normal, _) = windows();
    let active = b.active_tab_id(&normal, None);
    let count = b.tabs.len();
    tabs::open_requested_tab(&mut b, &TabsRequest::default());
    assert_eq!(b.tabs.len(), count);

    let request = TabsRequest {
        window: Some(normal.clone()),
        url: "https://opened.example".into(),
        active: Some(false),
        ..Default::default()
    };
    tabs::open_requested_tab(&mut b, &request);
    assert_eq!(b.tabs.len(), count + 1);
    assert_eq!(b.active_tab_id(&normal, None), active);

    let store = TabsRequest {
        url: WEB_STORE_EXTENSIONS.into(),
        window: Some("settings".into()),
        ..Default::default()
    };
    tabs::open_in_profile(&mut b, &store);
    let id = b.active_tab_id(&normal, None).unwrap();
    assert_eq!(b.tabs[&id].url, WEB_STORE_EXTENSIONS);
    assert_eq!(b.windows.len(), 2);
}

#[test]
fn unfocused_extension_windows_and_background_polling_keep_focus_and_cpu_quiet() {
    let b = bay_state::Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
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

// MARK: bridge.ts startWebStoreIntegration

#[test]
fn the_store_script_waits_once_in_each_loaded_document_and_drops_old_callbacks() {
    use super::web_store::{StoreContext, StorePages, removed_id};
    let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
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
    assert!(pages.follow(&b, |_| Some((1, 1))).is_empty());
    loading(&mut b, false);
    let first = pages.follow(&b, |_| Some((1, 1))).remove(0);
    assert_eq!(first.context.tab_id, tab);
    assert!(pages.follow(&b, |_| Some((1, 1))).is_empty());
    let current = StoreContext::capture(&b, &tab, (1, 1));
    assert!(pages.answered(&first, current.as_ref()));
    let second = pages.follow(&b, |_| Some((1, 1))).remove(0);
    assert!(!pages.answered(&first, current.as_ref()));
    // Reload and reinject at the same URL before the previous script replies.
    loading(&mut b, true);
    pages.follow(&b, |_| Some((1, 2)));
    loading(&mut b, false);
    let reloaded = pages.follow(&b, |_| Some((1, 2))).remove(0);
    let current = StoreContext::capture(&b, &tab, (1, 2));
    assert!(!pages.answered(&second, current.as_ref()));
    assert!(
        pages.follow(&b, |_| Some((1, 2))).is_empty(),
        "the old reply leaves the new listener waiting"
    );
    assert!(pages.answered(&reloaded, current.as_ref()));

    // A document epoch changes even if loading reports were coalesced away.
    let old = pages.follow(&b, |_| Some((1, 2))).remove(0);
    let latest = pages.follow(&b, |_| Some((1, 3))).remove(0);
    let current = StoreContext::capture(&b, &tab, (1, 3));
    assert!(!pages.answered(&old, current.as_ref()));
    assert!(pages.answered(&latest, current.as_ref()));

    let id = "abcdefghijklmnopabcdefghijklmnop";
    assert_eq!(removed_id(Some(&format!("\"{id}\""))).as_deref(), Some(id));
    assert!(removed_id(Some("\"x\"")).is_none() && removed_id(None).is_none());
}

#[test]
fn a_store_reply_never_uses_a_windows_new_profile() {
    use super::web_store::{StoreContext, StorePages};
    let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
    let window = b.create_window(CreateWindow {
        url: Some("https://chromewebstore.google.com/detail/a".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&window, None).unwrap();
    let source_profile = b.engine_profile(&b.tabs[&tab].space_id);
    let mut pages = StorePages::default();
    let request = pages.follow(&b, |_| Some((1, 1))).remove(0);
    assert_eq!(request.context.profile, source_profile);
    let other = b.create_space("Other", None, None, None, None);
    b.switch_space(&window, &other);
    assert!(StoreContext::capture(&b, &tab, (1, 1)).is_none());
    assert!(!pages.answered(&request, None));
    assert_eq!(request.context.profile, source_profile);
}

#[test]
fn replaced_or_canceled_install_work_cannot_complete_a_new_dialog() {
    let mut service = Service::default();
    let first = service.begin_install();
    assert!(service.is_current_install(first));
    service.begin_install(); // Cancel, while the engine still owns the first install.
    assert!(!service.is_current_install(first));
    let prompt = service.begin_install();
    assert!(!service.is_current_install(first));
    assert!(service.is_current_install(prompt));
}

#[test]
fn asynchronous_actions_remain_bound_to_the_selected_document_and_profiles() {
    let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
    let window = b.create_window(CreateWindow {
        url: Some("https://source.example/".into()),
        ..Default::default()
    });
    let initial = ActionContext::capture(&b, &window, |_| Some((1, 1))).unwrap();
    assert_eq!(
        ActionContext::capture(&b, &window, |_| Some((1, 1))),
        Some(initial.clone())
    );
    assert_ne!(
        ActionContext::capture(&b, &window, |_| Some((1, 2))),
        Some(initial.clone())
    );
    let other = b.create_space("Other", None, None, None, None);
    b.switch_space(&window, &other);
    assert_ne!(
        ActionContext::capture(&b, &window, |_| Some((1, 1))),
        Some(initial)
    );
}

#[test]
fn action_fallback_backs_off_and_queries_only_the_focused_window() {
    let (mut b, normal, private) = windows();
    let all = lists(vec![
        Extension {
            pinned: true,
            incognito: true,
            ..ext("a")
        },
        ext("b"),
    ]);
    b.ui.focused_window_id = Some(private.clone());
    let queries = |b: &Browser, fallback| {
        action_windows(&all, b, None, fallback)
            .map(|(w, ids)| (w.to_string(), ids))
            .collect::<Vec<_>>()
    };
    assert_eq!(queries(&b, true), [(private, vec![String::from("a")])]);
    assert_eq!(queries(&b, false).len(), 2);
    b.ui.focused_window_id = Some(normal.clone());
    assert_eq!(queries(&b, true), [(normal, vec![String::from("a")])]);
    let mut poll = service::ActionPoll::default();
    poll.refreshed(0., false);
    assert_eq!(poll.next, 1500.);
    for _ in 0..10 {
        poll.refreshed(poll.next, true);
    }
    poll.refreshed(100_000., true);
    assert_eq!(poll.next, 130_000.);
    poll.refreshed(101_000., false);
    assert_eq!(poll.next, 102_500.);
}
