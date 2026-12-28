use bay_runtime::mac_integration::{self as mac, Action, Command};
use bay_state::{
    Browser,
    store::{CreateWindow, NewTab},
};
use serde_json::json;

fn browser() -> Browser {
    Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms)
}

#[test]
fn private_and_internal_pages_never_offer_handoff() {
    let mut b = browser();
    let normal = b.create_window(CreateWindow {
        url: Some("https://example.com/".into()),
        ..Default::default()
    });
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://secret.example/".into()),
        ..Default::default()
    });
    let internal = b.create_window(CreateWindow::default());
    let activities = mac::activities(&b);
    let find = |id: &str| {
        activities
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["windowId"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(find(&normal)["url"], "https://example.com/");
    assert!(find(&private)["url"].is_null());
    assert!(find(&internal)["url"].is_null());
    b.close_window(&normal);
    assert!(
        !mac::activities(&b)
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["windowId"] == normal)
    );
}

#[test]
fn script_state_uses_visible_order_and_custom_titles() {
    let mut b = browser();
    let wid = b.create_window(CreateWindow {
        url: Some("https://example.com".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&wid, None).unwrap();
    b.tabs.get_mut(&tab).unwrap().custom_title = Some("My page".into());
    b.live.entry(tab.clone()).or_default().is_loading = true;
    let state = mac::script_state(&b);
    assert_eq!(
        state["windows"][0]["tabs"][0],
        json!({ "id":tab, "title":"My page", "url":"https://example.com", "pinned":false, "loading":true })
    );
}

#[test]
fn scripted_indices_match_the_list_with_another_spaces_essential() {
    let mut b = browser();
    let home = b.settings.default_space_id().to_owned();
    let work = b.create_space("Work", None, None, None, Some(&home));
    let wid = b.create_window(CreateWindow {
        url: Some("https://mail.example/".into()),
        ..Default::default()
    });
    let mail = b.active_tab_id(&wid, None).unwrap();
    b.pin_tabs(std::slice::from_ref(&mail), true);
    b.switch_space(&wid, &work);
    b.new_tab(&wid, NewTab::default()).unwrap();
    let state = mac::script_state(&b);
    let first = state["windows"][0]["tabs"][0]["id"].as_str().unwrap();
    assert_ne!(first, mail);
    mac::run(
        &mut b,
        Command::SetActiveTabIndex {
            window_id: wid.clone(),
            index: 1,
        },
    )
    .unwrap();
    assert_eq!(b.active_tab_id_ref(&wid, None), Some(first));
}

#[test]
fn scripting_rejects_missing_targets_and_invalid_one_based_indices() {
    let mut b = browser();
    let wid = b.create_window(CreateWindow::default());
    assert_eq!(
        mac::run(
            &mut b,
            Command::CloseTab {
                tab_id: "gone".into()
            }
        ),
        Err("That tab no longer exists.")
    );
    assert_eq!(
        mac::run(
            &mut b,
            Command::SetActiveTabIndex {
                window_id: wid.clone(),
                index: 0
            }
        ),
        Err("There’s no tab at that index.")
    );
    assert_eq!(
        mac::run(
            &mut b,
            Command::SetActiveTabIndex {
                window_id: wid,
                index: 100
            }
        ),
        Err("There’s no tab at that index.")
    );
}

#[test]
fn new_tab_creates_a_window_when_none_exists() {
    let mut b = browser();
    let result = mac::run(
        &mut b,
        Command::NewTab {
            window_id: None,
            url: Some("https://example.com".into()),
            index: None,
        },
    )
    .unwrap();
    let Action::Done(result) = result else {
        panic!("expected result")
    };
    assert!(b.windows.contains_key(result["windowId"].as_str().unwrap()));
    assert!(b.tabs.contains_key(result["tabId"].as_str().unwrap()));
}

#[test]
fn inserted_unpinned_tab_stays_after_pins() {
    let mut b = browser();
    let wid = b.create_window(CreateWindow::default());
    let pin = b
        .new_tab(
            &wid,
            NewTab {
                url: Some("https://pinned.example".into()),
                pinned: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let action = mac::run(
        &mut b,
        Command::NewTab {
            window_id: Some(wid.clone()),
            url: Some("https://example.com".into()),
            index: Some(0),
        },
    )
    .unwrap();
    let Action::Done(result) = action else {
        panic!("expected result")
    };
    let order = b.view_tab_ids(&wid, None);
    assert_eq!(order[0], pin);
    assert_eq!(order[1], result["tabId"]);
}

#[test]
fn private_window_cannot_focus_a_regular_profile() {
    let mut b = browser();
    b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let profile_id = b.space_order[0].clone();
    assert_eq!(
        mac::run(&mut b, Command::FocusProfile { profile_id }),
        Err("There’s no window to show the space in.")
    );
}

#[test]
fn script_close_mutates_before_reply_without_interactive_confirmations() {
    let mut b = browser();
    let wid = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://private.example".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&wid, None).unwrap();
    let result = mac::run(
        &mut b,
        Command::CloseTab {
            tab_id: tab.clone(),
        },
    )
    .unwrap();
    assert!(matches!(result, Action::Done(_)));
    assert!(!b.tabs.contains_key(&tab));
    let second = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    mac::run(
        &mut b,
        Command::CloseWindow {
            window_id: second.clone(),
        },
    )
    .unwrap();
    assert!(!b.windows.contains_key(&second));
}

#[test]
fn dock_lists_main_windows_without_private_page_details() {
    let mut b = browser();
    let normal = b.create_window(CreateWindow::default());
    let private = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://secret.example/".into()),
        ..Default::default()
    });
    b.create_window(CreateWindow {
        small: true,
        ..Default::default()
    });
    let windows = mac::dock_windows(&b);
    assert_eq!(windows.len(), 2);
    assert!(windows.contains(&json!({"id":normal,"title":b.window_title(&normal)})));
    assert!(windows.contains(&json!({"id":private,"title":"Incognito Window"})));
    assert_eq!(b.settings.flag("dockWindowCount"), Some(false));
}
