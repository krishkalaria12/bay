//! Chrome's history shown per engine profile, and its changes applied as they come.

use crate::support;

use bay_state::JsNumber;
use bay_state::store::{
    CreateWindow, Effect, HistoryChange, HistoryEntry, HistoryRow, MAX_HISTORY,
};
use support::browser;

fn entry(url: &str, last: f64) -> HistoryEntry {
    HistoryEntry {
        url: url.into(),
        title: url.into(),
        favicon: None,
        visits: JsNumber(1.),
        last_visit: JsNumber(last),
        visit_times: Some(vec![JsNumber(last)]),
    }
}

#[test]
fn a_read_shows_web_pages_newest_first() {
    let mut b = browser();
    let profile = b.engine_profiles()[0].clone();
    b.set_history_view(
        &profile,
        vec![
            entry("https://a.com/", 1.),
            entry("chrome-extension://x/page", 3.),
            entry("https://b.com/", 2.),
        ],
    );
    let space = b.settings.default_space_id().to_owned();
    let urls = urls(&b, &space);
    assert_eq!(urls, ["https://b.com/", "https://a.com/"]);
    assert!(b.history_is_ready(&space));
}

#[test]
fn visits_move_a_page_up_and_deletions_drop_it() {
    let mut b = browser();
    let profile = b.engine_profiles()[0].clone();
    let space = b.settings.default_space_id().to_owned();
    b.set_history_view(
        &profile,
        vec![entry("https://a.com/", 1.), entry("https://b.com/", 2.)],
    );
    let visit = HistoryChange::Visit {
        url: "https://a.com/".into(),
        title: "A".into(),
        visits: 2.,
        at: 5.,
    };
    assert!(b.apply_history_change(&profile, &visit));
    assert_eq!(b.history_of(&space)[0].url, "https://a.com/");
    assert_eq!(b.history_of(&space)[0].visits.0, 2.);
    assert!(
        b.apply_history_change(&profile, &visit),
        "the same visit twice is one"
    );
    assert_eq!(
        b.history_of(&space)[0].visit_times.as_ref().unwrap().len(),
        2
    );
    b.apply_history_change(
        &profile,
        &HistoryChange::Deleted {
            all: false,
            urls: vec!["https://b.com/".into()],
        },
    );
    assert_eq!(b.history_of(&space).len(), 1);
    assert!(
        !b.apply_history_change(
            &profile,
            &HistoryChange::Deleted {
                all: true,
                urls: vec![]
            }
        ),
        "a range deleted is read again"
    );
}

#[test]
fn a_history_has_a_new_revision_after_every_change_and_only_then() {
    let mut b = browser();
    let profile = b.engine_profiles()[0].clone();
    let space = b.settings.default_space_id().to_owned();
    assert_eq!(b.history_revision("gone"), 0);
    let mut seen = std::collections::HashSet::from([b.history_revision(&space)]);
    let mut changed = |b: &bay_state::Browser, what: &str| {
        assert!(seen.insert(b.history_revision(&space)), "{what}");
    };
    let read = || {
        (0..20)
            .map(|i| entry(&format!("https://a.com/{i}"), f64::from(i)))
            .collect::<Vec<_>>()
    };
    b.set_history_view(&profile, read());
    changed(&b, "a read");
    b.set_history_view(&profile, read());
    changed(&b, "the same read again");
    for (what, change) in [
        (
            "a visit",
            HistoryChange::Visit {
                url: "https://b.com/".into(),
                title: "B".into(),
                visits: 1.,
                at: 50.,
            },
        ),
        (
            "a new title",
            HistoryChange::Modified(vec![("https://b.com/".into(), "New".into(), 1.)]),
        ),
        (
            "a deletion",
            HistoryChange::Deleted {
                all: false,
                urls: vec!["https://b.com/".into()],
            },
        ),
    ] {
        b.apply_history_change(&profile, &change);
        changed(&b, what);
    }
    b.edit_history_view(&space, |list| list.truncate(10));
    changed(&b, "sync");
    b.remove_history(&space, &["https://a.com/19".into()]);
    changed(&b, "a page removed");
    b.import_history(
        &space,
        &[HistoryRow {
            url: "https://c.com/".into(),
            title: "C".into(),
            visits: 1.,
            last_visit: 3.,
        }],
    );
    changed(&b, "an import");
    b.clear_history(&space, Some(15.));
    changed(&b, "a range cleared");
    b.clear_history(&space, None);
    changed(&b, "all of it cleared");

    let settled = b.history_revision(&space);
    let window = b.create_window(CreateWindow::default());
    let tab = b.active_tab_id(&window, None).unwrap();
    b.navigated(&tab, "https://a.com/", "A", Default::default());
    assert_eq!(b.history_revision(&space), settled, "a tab isn't history");
    let mut copy = b.clone();
    copy.set_history_view(&profile, read());
    b.set_history_view(&profile, read());
    assert_ne!(b.history_revision(&space), copy.history_revision(&space));
}

fn urls<'a>(b: &'a bay_state::Browser, space: &str) -> Vec<&'a str> {
    b.history_of(space).iter().map(|h| h.url.as_str()).collect()
}

/// The default space and four more sharing its sign-ins.
fn five_sharing(b: &mut bay_state::Browser) -> Vec<String> {
    let first = b.settings.default_space_id().to_owned();
    let mut spaces = vec![first.clone()];
    for _ in 0..4 {
        spaces.push(b.create_space("Shared", None, None, None, Some(&first)));
    }
    spaces
}

#[test]
fn spaces_sharing_a_profile_see_one_list() {
    let mut b = browser();
    let spaces = five_sharing(&mut b);
    let own = b.create_space("Own", None, None, None, None);
    b.set_history_view(
        "",
        vec![entry("https://a.com/", 1.), entry("https://b.com/", 2.)],
    );
    let visit = HistoryChange::Visit {
        url: "https://a.com/".into(),
        title: "A".into(),
        visits: 2.,
        at: 5.,
    };
    assert!(b.apply_history_change("", &visit));
    assert_eq!(b.histories().count(), 1, "one list is held");
    for space in &spaces {
        assert!(b.history_is_ready(space));
        assert_eq!(urls(&b, space), ["https://a.com/", "https://b.com/"]);
        assert!(std::ptr::eq(b.history_of(space), b.history_of(&spaces[0])));
    }
    assert!(b.history_of(&own).is_empty() && !b.history_is_ready(&own));
    // A space made later shows it at once.
    let late = b.create_space("Late", None, None, None, Some(&spaces[2]));
    assert!(b.history_is_ready(&late));
    assert_eq!(b.history_of(&late).len(), 2);
}

#[test]
fn removing_clearing_and_importing_reach_every_sharing_space_with_one_ask() {
    let mut b = browser();
    let spaces = five_sharing(&mut b);
    b.set_history_view(
        "",
        vec![entry("https://a.com/", 1.), entry("https://b.com/", 9.)],
    );
    b.take_effects();
    b.remove_history(&spaces[3], &["https://a.com/".into()]);
    assert_eq!(
        b.take_effects(),
        [Effect::DeleteHistoryUrls {
            profile: String::new(),
            urls: vec!["https://a.com/".into()]
        }]
    );
    let row = HistoryRow {
        url: "https://c.com/".into(),
        title: "C".into(),
        visits: 1.,
        last_visit: 3.,
    };
    assert_eq!(b.import_history(&spaces[1], std::slice::from_ref(&row)), 1);
    assert_eq!(b.import_history(&spaces[4], std::slice::from_ref(&row)), 0);
    for space in &spaces {
        assert_eq!(urls(&b, space), ["https://b.com/", "https://c.com/"]);
    }
    b.clear_history(&spaces[2], Some(5.));
    for space in &spaces {
        assert_eq!(urls(&b, space), ["https://c.com/"]);
    }
    b.clear_history(&spaces[2], None);
    assert!(spaces.iter().all(|s| b.history_of(s).is_empty()));
    assert!(b.history_is_ready(&spaces[0]), "cleared, not unread");
}

#[test]
fn a_private_space_has_no_history() {
    let mut b = browser();
    b.set_history_view("", vec![entry("https://a.com/", 1.)]);
    let private = |b: &mut bay_state::Browser, context: Option<String>| {
        let w = b.create_window(CreateWindow {
            incognito: true,
            private_context: context,
            ..Default::default()
        });
        b.windows[&w].space_id.clone()
    };
    let first = private(&mut b, None);
    // A window opened from another private one shares its profile.
    let second = private(&mut b, Some(first.clone()));
    b.take_effects();
    for space in [&first, &second] {
        let profile = b.engine_profile(space);
        b.set_history_view(&profile, vec![entry("https://secret.com/", 2.)]);
        let visit = HistoryChange::Visit {
            url: "https://secret.com/".into(),
            title: String::new(),
            visits: 1.,
            at: 3.,
        };
        assert!(b.apply_history_change(&profile, &visit));
        b.clear_history(space, None);
        b.remove_history(space, &["https://a.com/".into()]);
        b.edit_history_view(space, |list| list.push(entry("https://secret.com/", 4.)));
        assert!(b.history_of(space).is_empty());
        assert!(!b.history_is_ready(space));
        assert_eq!(b.history_revision(space), 0);
        assert_eq!(b.history_floor_of(space), None);
    }
    assert!(b.take_effects().is_empty());
    let all: Vec<_> = b.histories().map(|(p, list)| (p, list.len())).collect();
    assert_eq!(all, [("", 1)], "the regular profile's list is untouched");
}

#[test]
fn a_profiles_history_goes_with_its_last_space() {
    let mut b = browser();
    let work = b.create_space("Work", None, None, None, None);
    let shared = b.create_space("Shared", None, None, None, Some(&work));
    let profile = b.engine_profile(&work);
    b.set_history_view(&profile, vec![entry("https://work.com/", 1.)]);
    b.delete_space(&work);
    assert!(b.history_of(&work).is_empty());
    assert_eq!(urls(&b, &shared), ["https://work.com/"]);
    assert!(b.history_is_ready(&shared));
    b.delete_space(&shared);
    assert_eq!(b.histories().count(), 0);
    // An answer that arrives after the last space went is dropped.
    b.set_history_view(&profile, vec![entry("https://work.com/", 1.)]);
    let again = b.create_space("Again", None, None, None, None);
    b.spaces[&again].profile_id = Some(profile);
    assert!(!b.history_is_ready(&again));
    assert!(b.history_of(&again).is_empty());
}

#[test]
fn a_full_views_floor_is_shared_and_only_rises_between_reads() {
    let mut b = browser();
    let spaces = five_sharing(&mut b);
    let full = (0..MAX_HISTORY)
        .map(|i| entry(&format!("https://a.com/{i}"), 100. + i as f64))
        .collect();
    b.set_history_view("", full);
    let visit = HistoryChange::Visit {
        url: "https://new.com/".into(),
        title: String::new(),
        visits: 1.,
        at: 1e6,
    };
    b.apply_history_change("", &visit);
    assert!(
        spaces
            .iter()
            .all(|s| b.history_floor_of(s) == Some(101.) && b.history_of(s).len() == MAX_HISTORY)
    );
    b.set_history_view("", vec![entry("https://a.com/", 1.)]);
    assert_eq!(b.history_floor_of(&spaces[4]), None);
}

#[test]
fn bulk_remove_history_drops_entries_archived_tabs_and_undo_for_many_urls() {
    let mut b = browser();
    let default_space = b.settings.default_space_id().to_owned();
    let shared_space = b.create_space("Shared", None, None, None, Some(&default_space));
    let other_space = b.create_space("Other", None, None, None, None);
    let w = b.create_window(CreateWindow {
        space_id: Some(default_space.clone()),
        url: Some("https://keep.example/".into()),
        ..Default::default()
    });

    // Populate 5,000 history entries in default profile + 1 entry in separate profile.
    let full: Vec<HistoryEntry> = (0..MAX_HISTORY)
        .map(|i| entry(&format!("https://bulk-{i}.example/p/{i}"), 1000. + i as f64))
        .collect();
    b.set_history_view("", full);
    let other_profile = b.engine_profile(&other_space);
    b.set_history_view(
        &other_profile,
        vec![entry("https://bulk-0.example/p/0", 5000.)],
    );

    // Create and close tabs in default_space, shared_space, and other_space so closed_tabs
    // and sidebar_undo hold entries matching both removed and kept URLs.
    let mut closed_urls = Vec::new();
    for i in [0usize, 15, 2999, 3000, 4999] {
        let url = format!("https://bulk-{i}.example/p/{i}");
        let tab = b
            .new_tab(
                &w,
                bay_state::store::NewTab {
                    url: Some(url.clone()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        b.close_tab(&tab);
        closed_urls.push(url);
    }
    let w_other = b.create_window(CreateWindow {
        space_id: Some(other_space.clone()),
        url: Some("https://other-keep.example/".into()),
        ..Default::default()
    });
    let other_tab = b
        .new_tab(
            &w_other,
            bay_state::store::NewTab {
                url: Some("https://bulk-0.example/p/0".into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap();
    b.close_tab(&other_tab);

    b.take_effects();

    // Remove 3,000 URLs (> 8 HashSet threshold) from the shared space.
    let to_remove: Vec<String> = (0..3_000)
        .map(|i| format!("https://bulk-{i}.example/p/{i}"))
        .collect();
    b.remove_history(&shared_space, &to_remove);

    // Remaining 2,000 history entries are newest-first (4999 down to 3000).
    let remaining = urls(&b, &default_space);
    assert_eq!(remaining.len(), 2_000);
    assert_eq!(remaining[0], "https://bulk-4999.example/p/4999");
    assert_eq!(remaining[1_999], "https://bulk-3000.example/p/3000");

    // Closed tabs for removed URLs in default profile are gone; kept URLs and other profile remain.
    let default_closed: Vec<&str> = b
        .closed_tabs
        .iter()
        .filter(|c| c.tab.space_id == default_space)
        .map(|c| c.tab.url.as_str())
        .collect();
    assert_eq!(
        default_closed,
        vec![
            "https://bulk-3000.example/p/3000",
            "https://bulk-4999.example/p/4999",
        ]
    );
    assert!(
        b.closed_tabs
            .iter()
            .any(|c| c.tab.space_id == other_space && c.tab.url == "https://bulk-0.example/p/0"),
        "other profile's archived tabs must not be affected"
    );
    assert_eq!(
        urls(&b, &other_space),
        ["https://bulk-0.example/p/0"],
        "other profile's history must not be affected"
    );
    assert_eq!(
        b.take_effects(),
        [Effect::DeleteHistoryUrls {
            profile: String::new(),
            urls: to_remove,
        }]
    );
}
