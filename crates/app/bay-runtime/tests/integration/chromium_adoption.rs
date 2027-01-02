//! Pure store/plan regressions for the Chromium adapter. No native host is loaded.
#[allow(dead_code)]
#[path = "../../../../ui/bay-platform/src/adoption.rs"]
mod adoption;
use adoption::{Offer, PrivateMove};
use bay_runtime::{PageOp, Pages};
use bay_state::{
    Browser,
    store::{CreateWindow, Effect},
};

pub(super) fn browser() -> Browser {
    Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms)
}
fn offer(id: &str) -> Offer<'_> {
    Offer {
        id,
        url: "https://example.test/form",
        profile: "",
        private: false,
        source: None,
        source_offer: None,
        source_window: None,
        disposition: "window",
        frame: None,
        size: None,
        launch: false,
    }
}
#[test]
fn chromes_startup_new_tab_page_never_joins_the_session() {
    let mut b = browser();
    b.create_window(CreateWindow::default());
    for url in [
        "chrome://newtab/",
        "bay://newtab/",
        "chrome://new-tab-page/",
    ] {
        let startup = Offer {
            url,
            launch: true,
            ..offer("bay-tab:startup")
        };
        assert!(!adoption::accept(&mut b, startup), "{url}");
    }
    assert_eq!((b.windows.len(), b.tabs.len()), (1, 1));
}
#[test]
fn starting_bay_again_opens_its_own_empty_window() {
    let mut b = browser();
    let first = b.create_window(CreateWindow::default());
    let again = Offer {
        url: "bay://newtab/",
        ..offer("bay-tab:again")
    };
    assert!(
        !adoption::accept(&mut b, again),
        "chrome's page is released"
    );
    assert_eq!(b.windows.len(), 2);
    let opened = b.windows.keys().find(|id| **id != first).unwrap().clone();
    let tab = &b.tabs[&b.active_tab_id(&opened, None).unwrap()];
    assert_eq!((tab.url.as_str(), tab.adopt_id.as_deref()), ("", None));
}

fn offer_blank_window(b: &mut Browser, launch: bool, private: bool) -> String {
    assert!(!adoption::accept(
        b,
        Offer {
            url: "chrome://newtab/",
            launch,
            private,
            ..offer("bay-tab:blank")
        },
    ));
    // HoldShow sends the active page first, then every sibling refers to that same offer.
    let expected: Vec<_> = (0..12).map(|i| format!("bay-tab:{i}")).collect();
    for id in &expected {
        assert!(adoption::accept(
            b,
            Offer {
                launch,
                private,
                disposition: "background",
                source_offer: Some("bay-tab:blank"),
                ..offer(id)
            },
        ));
    }
    let mut adopted = b.tabs.values().filter(|t| t.adopt_id.is_some());
    let window = adopted.next().unwrap().window_id.clone();
    assert!(adopted.all(|t| t.window_id == window));
    let ordered: Vec<_> = b
        .view_tab_ids(&window, None)
        .iter()
        .filter_map(|id| b.tabs[id].adopt_id.clone())
        .collect();
    assert_eq!(ordered, expected);
    assert!(!b.to_session_json().unwrap().contains("bay-tab:blank"));
    window
}

#[test]
fn blank_startup_groups_siblings_without_replacing_the_active_tab() {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        url: Some("https://saved.test".into()),
        ..Default::default()
    });
    let active = b.active_tab_id(&window, None);
    assert_eq!(offer_blank_window(&mut b, true, false), window);
    assert_eq!((b.windows.len(), b.tabs.len()), (1, 13));
    assert_eq!(b.active_tab_id(&window, None), active);
}

#[test]
fn blank_startup_without_a_matching_main_window_opens_only_one() {
    let mut b = browser();
    let other = b.create_space("Work", None, None, None, None);
    b.create_window(CreateWindow {
        space_id: Some(other),
        ..Default::default()
    });
    b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    b.create_window(CreateWindow {
        small: true,
        space_id: Some(bay_state::store::DEFAULT_SPACE_ID.into()),
        ..Default::default()
    });
    let window = offer_blank_window(&mut b, true, false);
    assert_eq!(b.windows.len(), 4);
    let dest = &b.windows[&window];
    assert!(!dest.incognito && !dest.is_small());
    assert_eq!(b.engine_profile(&dest.space_id), "");
}

#[test]
fn blank_relaunch_groups_siblings_behind_bays_new_tab() {
    let mut b = browser();
    let first = b.create_window(CreateWindow::default());
    let window = offer_blank_window(&mut b, false, false);
    assert_eq!((b.windows.len(), b.tabs.len()), (2, 14));
    assert_ne!(window, first);
    let active = &b.tabs[&b.active_tab_id(&window, None).unwrap()];
    assert_eq!(
        (active.url.as_str(), active.adopt_id.as_deref()),
        ("", None)
    );
}

#[test]
fn blank_private_launch_groups_siblings_in_the_new_private_window() {
    let mut b = browser();
    b.create_window(CreateWindow::default());
    let window = offer_blank_window(&mut b, true, true);
    assert_eq!(b.windows.len(), 2);
    assert!(b.windows[&window].incognito);
}

#[test]
fn launch_keeps_an_address_and_a_private_window() {
    let mut b = browser();
    let page = Offer {
        launch: true,
        ..offer("bay-tab:page")
    };
    assert!(adoption::accept(&mut b, page));
    let private = Offer {
        url: "chrome://newtab/",
        private: true,
        launch: true,
        ..offer("bay-tab:private")
    };
    assert!(!adoption::accept(&mut b, private));
    assert!(b.windows.values().any(|w| w.incognito));
    assert!(
        b.tabs
            .values()
            .any(|t| t.url == "https://example.test/form")
    );
}
/// A link that starts Bay, and a second one given with it.
fn launch_with_links(b: &mut Browser) {
    let first = Offer {
        launch: true,
        ..offer("bay-tab:link")
    };
    assert!(adoption::accept(b, first));
    let second = Offer {
        launch: true,
        disposition: "background",
        source_offer: Some("bay-tab:link"),
        ..offer("bay-tab:second")
    };
    assert!(adoption::accept(b, second));
}

#[test]
fn a_link_that_starts_bay_opens_in_the_restored_window() {
    let mut b = browser();
    let saved = b.create_window(CreateWindow {
        url: Some("https://saved.test".into()),
        ..Default::default()
    });
    b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    launch_with_links(&mut b);
    assert_eq!(b.windows.len(), 2, "no window is added");
    let active = &b.tabs[&b.active_tab_id(&saved, None).unwrap()];
    assert_eq!(active.adopt_id.as_deref(), Some("bay-tab:link"));
    assert_eq!(b.view_tab_ids(&saved, None).len(), 3);
    assert_eq!(b.ui.focused_window_id.as_ref(), Some(&saved));
}

#[test]
fn a_link_that_starts_bay_opens_a_window_without_one_to_use_or_when_asked() {
    let mut other_profile = browser();
    let work = other_profile.create_space("Work", None, None, None, None);
    other_profile.create_window(CreateWindow {
        space_id: Some(work),
        ..Default::default()
    });
    let mut asked = browser();
    asked.create_window(CreateWindow::default());
    asked.settings.set(
        "externalLinkDefault",
        serde_json::json!({"kind": "newWindow"}),
    );
    for mut b in [other_profile, asked] {
        launch_with_links(&mut b);
        assert_eq!(b.windows.len(), 2);
    }
}

#[test]
fn external_private_launch_retains_offer_in_a_private_window() {
    let mut b = browser();
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            ..offer("bay-tab:private")
        },
    );
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("bay-tab:private"))
        .unwrap();
    assert!(b.windows[&tab.window_id].incognito);
    let mut pages = Pages::default();
    let ops = pages.plan(&b, false, &|_| true);
    assert!(ops.iter().any(|op| matches!(op, PageOp::Create(spec) if spec.adopt_id.as_deref() == Some("bay-tab:private"))));
    assert!(!ops.iter().any(|op| matches!(op, PageOp::Load { .. })));
}
#[test]
fn external_profile_without_an_existing_space_keeps_its_profile() {
    let mut b = browser();
    adoption::accept(
        &mut b,
        Offer {
            profile: "Profile 7",
            ..offer("bay-tab:profile")
        },
    );
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("bay-tab:profile"))
        .unwrap();
    assert_eq!(b.engine_profile(&tab.space_id), "Profile 7");
}
#[test]
fn one_external_launch_batch_stays_in_one_private_context() {
    let mut b = browser();
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            ..offer("bay-tab:first")
        },
    );
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            disposition: "background",
            source_offer: Some("bay-tab:first"),
            ..offer("bay-tab:second")
        },
    );
    assert_eq!(b.windows.len(), 1);
    assert_eq!(b.tabs.len(), 2);
    assert_eq!(
        b.tabs.values().next().unwrap().space_id,
        b.tabs.values().last().unwrap().space_id
    );
}
#[test]
fn window_open_blank_popup_keeps_the_original_adoption_token_and_session() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://example.test".into()),
        ..Default::default()
    });
    let opener = b.active_tab_id(&source, None).unwrap();
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            url: "about:blank",
            source: Some(&opener),
            disposition: "popup",
            ..offer("bay-tab:popup")
        },
    );
    let popup = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("bay-tab:popup"))
        .unwrap();
    assert_ne!(popup.window_id, source);
    assert_eq!(
        b.engine_profile(&popup.space_id),
        b.engine_profile(&b.windows[&source].space_id)
    );
    assert_eq!(popup.url, "about:blank");
}
#[test]
fn private_tearoff_hands_off_the_same_page_and_failed_creation_restores_source() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://example.test".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&source, None).unwrap();
    let mut pages = Pages::default();
    pages.plan(&b, false, &|_| true);
    let target = bay_runtime::windows::drop_tabs_outside_with_private(
        &mut b,
        std::slice::from_ref(&tab),
        &source,
        -10.,
        100.,
    )
    .unwrap();
    assert_ne!(b.windows[&source].space_id, b.windows[&target].space_id);
    assert_eq!(
        b.engine_profile(&b.windows[&source].space_id),
        b.engine_profile(&b.windows[&target].space_id)
    );
    let ops = pages.plan(&b, false, &|id| id == source);
    assert!(
        ops.iter().any(
            |op| matches!(op, PageOp::Remove { tab_id, hand_off: true, .. } if *tab_id == tab)
        )
    );
    let moved = PrivateMove {
        tab: tab.clone(),
        source: source.clone(),
        has_page: true,
    };
    adoption::restore(&mut b, &target, &[moved]);
    assert_eq!(b.tabs[&tab].window_id, source);
    assert!(!b.windows.contains_key(&target));
    assert!(b.view_tab_ids(&source, None).contains(&tab));
    let ops = pages.plan(&b, false, &|_| true);
    assert!(
        !ops.iter()
            .any(|op| matches!(op, PageOp::Release { tab_id } if *tab_id == tab))
    );
}
#[test]
fn existing_unrelated_private_windows_and_regular_windows_reject_private_moves() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let other = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let regular = b.create_window(CreateWindow::default());
    let tab = b.active_tab_id(&source, None).unwrap();
    b.move_tabs_to_window(std::slice::from_ref(&tab), Some(&other));
    assert_eq!(b.tabs[&tab].window_id, source);
    b.move_tabs_to_window(std::slice::from_ref(&tab), Some(&regular));
    assert_eq!(b.tabs[&tab].window_id, source);
    assert!(bay_runtime::windows::drop_tabs_outside(&mut b, &[tab], &source, -10., 100.).is_none());
}
#[test]
fn closing_one_shared_private_frame_keeps_the_session_until_the_last_frame() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let tab = b.active_tab_id(&source, None).unwrap();
    let target =
        bay_runtime::windows::drop_tabs_outside_with_private(&mut b, &[tab], &source, -10., 100.)
            .unwrap();
    b.take_effects();
    b.close_window(&source);
    assert!(
        !b.take_effects()
            .iter()
            .any(|effect| matches!(effect, Effect::EndPrivateSession { .. }))
    );
    b.close_window(&target);
    assert!(
        b.take_effects()
            .iter()
            .any(|effect| matches!(effect, Effect::EndPrivateSession { .. }))
    );
}
#[test]
fn a_private_tearoff_rejects_a_mixed_selection_without_creating_a_window() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let other = b.create_window(CreateWindow::default());
    let tab = b.active_tab_id(&source, None).unwrap();
    let regular = b.active_tab_id(&other, None).unwrap();
    assert!(
        bay_runtime::windows::drop_tabs_outside_with_private(
            &mut b,
            &[tab, regular],
            &source,
            -10.,
            100.
        )
        .is_none()
    );
    assert_eq!(b.windows.len(), 2);
}
#[test]
fn reoffering_a_token_does_not_duplicate_the_page() {
    let mut b = browser();
    adoption::accept(&mut b, offer("bay-tab:same"));
    adoption::accept(&mut b, offer("bay-tab:same"));
    assert_eq!(b.tabs.len(), 1);
}

#[test]
fn private_context_is_transient_and_never_serialized_or_restored_from_json() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    let tab = b.active_tab_id(&source, None).unwrap();
    let target =
        bay_runtime::windows::drop_tabs_outside_with_private(&mut b, &[tab], &source, -10., 100.)
            .unwrap();
    assert!(b.windows[&target].private_context.is_some());
    let mut value = serde_json::to_value(&b.windows[&target]).unwrap();
    assert!(value.get("privateContext").is_none());
    value["privateContext"] = serde_json::json!("incognito:forged");
    let restored: bay_state::model::BrowserWindow = serde_json::from_value(value).unwrap();
    assert!(restored.private_context.is_none());
    let session = serde_json::to_value(b.to_session()).unwrap();
    assert!(!session.to_string().contains("privateContext"));
}
#[test]
fn restoring_one_failed_private_frame_keeps_a_successful_sibling_unchanged() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://one.test".into()),
        ..Default::default()
    });
    let first = b.active_tab_id(&source, None).unwrap();
    let second = b
        .new_tab(
            &source,
            bay_state::store::NewTab {
                url: Some("https://two.test".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let one = bay_runtime::windows::drop_tabs_outside_with_private(
        &mut b,
        std::slice::from_ref(&first),
        &source,
        -10.,
        100.,
    )
    .unwrap();
    let two = bay_runtime::windows::drop_tabs_outside_with_private(
        &mut b,
        std::slice::from_ref(&second),
        &source,
        -10.,
        100.,
    )
    .unwrap();
    adoption::restore(
        &mut b,
        &two,
        &[PrivateMove {
            tab: second.clone(),
            source: source.clone(),
            has_page: true,
        }],
    );
    assert_eq!(b.tabs[&first].window_id, one);
    assert_eq!(b.tabs[&second].window_id, source);
    assert_eq!(
        b.view_tab_ids(&one, None).as_slice(),
        std::slice::from_ref(&first)
    );
    b.close_window(&source);
    assert!(b.tabs.contains_key(&first));
    assert_eq!(b.tabs[&first].window_id, one);
}

#[test]
fn external_open_into_an_existing_empty_private_frame_keeps_that_frame() {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        incognito: true,
        ..Default::default()
    });
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            source_window: Some(&window),
            disposition: "foreground",
            ..offer("bay-tab:external-existing")
        },
    );
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("bay-tab:external-existing"))
        .unwrap();
    assert_eq!(tab.window_id, window);
    assert_eq!(b.windows.len(), 1);
}

#[test]
fn expired_external_offer_preserves_the_existing_destination_and_other_pages() {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        url: Some("https://working.test".into()),
        ..Default::default()
    });
    let original = b.active_tab_id(&window, None).unwrap();
    let mut windows = bay_runtime::Windows::default();
    windows.plan(&b);
    adoption::accept(
        &mut b,
        Offer {
            source_window: Some(&window),
            disposition: "foreground",
            ..offer("expired")
        },
    );
    let mut pending = adoption::PendingOffers::default();
    pending.track(&b, "expired");
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("expired"))
        .unwrap()
        .id
        .clone();
    // This flag enables mount-failure reporting without detaching the adapter.
    assert!(pending.contains(&tab));
    assert_eq!(pending.reject(&mut b, &tab).as_deref(), Some("expired"));
    assert!(pending.reject(&mut b, &tab).is_none());
    assert!(b.tabs.contains_key(&original));
    assert!(b.windows.contains_key(&window));
    assert!(windows.is_open(&window));
    assert!(b.closed_tabs.is_empty());
}

#[test]
fn an_ordinary_failed_window_keeps_its_tabs_and_allows_another_opening() {
    let mut b = browser();
    let window = b.create_window(CreateWindow {
        url: Some("https://saved.test/form".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&window, None).unwrap();
    let mut windows = bay_runtime::Windows::default();
    windows.plan(&b);
    let mut pending = adoption::PendingOffers::default();
    assert!(
        pending
            .failed_window(&mut b, &mut windows, &window, &[])
            .is_empty()
    );
    assert!(!windows.is_open(&window));
    assert!(b.windows.is_empty(), "Reopen must not see a phantom window");
    assert_eq!(b.tabs[&tab].url, "https://saved.test/form");
    assert!(b.tabs[&tab].window_id.is_empty());
    assert!(!b.tabs[&tab].is_loaded());
    assert!(windows.plan(&b).is_empty());

    let reopened = b.create_window(CreateWindow::default());
    assert!(
        windows
            .plan(&b)
            .iter()
            .any(|op| { matches!(op, bay_runtime::WindowOp::Open(spec) if spec.id == reopened) })
    );
    assert!(b.tabs.contains_key(&tab));
}

#[test]
fn either_window_creation_failure_releases_all_offers_and_clears_the_planner() {
    for private in [false, true] {
        let mut b = browser();
        let mut pending = adoption::PendingOffers::default();
        adoption::accept(
            &mut b,
            Offer {
                private,
                ..offer("first")
            },
        );
        pending.track(&b, "first");
        adoption::accept(
            &mut b,
            Offer {
                private,
                source_offer: Some("first"),
                disposition: "background",
                ..offer("second")
            },
        );
        pending.track(&b, "second");
        let window = b
            .tabs
            .values()
            .find(|t| t.adopt_id.as_deref() == Some("first"))
            .unwrap()
            .window_id
            .clone();
        let mut windows = bay_runtime::Windows::default();
        windows.plan(&b);
        assert!(windows.is_open(&window));
        let mut released = pending.failed_window(&mut b, &mut windows, &window, &[]);
        released.sort();
        assert_eq!(released, ["first", "second"]);
        assert!(!b.windows.contains_key(&window));
        assert!(!windows.is_open(&window));
        assert!(b.tabs.is_empty());
        assert!(b.closed_tabs.is_empty());
        assert!(windows.plan(&b).is_empty());
        assert!(
            pending
                .failed_window(&mut b, &mut windows, &window, &[])
                .is_empty()
        );
    }
}

#[test]
fn completed_or_removed_external_offers_have_one_terminal_owner() {
    let mut b = browser();
    let mut pending = adoption::PendingOffers::default();
    adoption::accept(&mut b, offer("mounted"));
    pending.track(&b, "mounted");
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("mounted"))
        .unwrap()
        .id
        .clone();
    pending.mounted(&tab);
    b.remove_tab(&tab);
    assert!(pending.removed(&b).is_empty());
    adoption::accept(&mut b, offer("closed"));
    pending.track(&b, "closed");
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("closed"))
        .unwrap()
        .id
        .clone();
    b.discard_tab(&tab);
    assert_eq!(pending.removed(&b), ["closed"]);
    assert!(pending.removed(&b).is_empty());
}

#[test]
fn a_failed_private_popup_is_rejected_instead_of_restored_as_a_moved_tab() {
    let mut b = browser();
    let source = b.create_window(CreateWindow {
        incognito: true,
        url: Some("https://opener.test".into()),
        ..Default::default()
    });
    let opener = b.active_tab_id(&source, None).unwrap();
    adoption::accept(
        &mut b,
        Offer {
            private: true,
            source: Some(&opener),
            disposition: "popup",
            ..offer("popup")
        },
    );
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("popup"))
        .unwrap()
        .clone();
    let mut pending = adoption::PendingOffers::default();
    pending.track(&b, "popup");
    let mut windows = bay_runtime::Windows::default();
    windows.plan(&b);
    let moves = [PrivateMove {
        tab: tab.id.clone(),
        source: source.clone(),
        has_page: false,
    }];
    assert_eq!(
        pending.failed_window(&mut b, &mut windows, &tab.window_id, &moves),
        ["popup"]
    );
    assert!(b.tabs.contains_key(&opener));
    assert!(!b.tabs.contains_key(&tab.id));
    assert!(windows.is_open(&source));
    assert!(!windows.is_open(&tab.window_id));
}

#[test]
fn closing_a_regular_window_releases_the_offer_but_keeps_its_unloaded_tab() {
    let mut b = browser();
    adoption::accept(&mut b, offer("closed-window"));
    let mut pending = adoption::PendingOffers::default();
    pending.track(&b, "closed-window");
    let tab = b
        .tabs
        .values()
        .find(|t| t.adopt_id.as_deref() == Some("closed-window"))
        .unwrap()
        .clone();
    b.close_window(&tab.window_id);
    assert!(b.tabs.contains_key(&tab.id));
    assert!(b.tabs[&tab.id].adopt_id.is_none());
    assert_eq!(pending.removed(&b), ["closed-window"]);
    assert!(!pending.contains(&tab.id));
    assert!(pending.removed(&b).is_empty());
    assert!(b.tabs.contains_key(&tab.id));
}
