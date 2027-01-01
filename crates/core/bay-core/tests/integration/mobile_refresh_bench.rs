//! What a store change costs the phone apps: reading the state back after it, the search field's index, and the rows
//! a scrolling list asks for. Run with
//! `cargo test --profile app --locked -p bay-core --test integration mobile_refresh -- --ignored --nocapture`.

use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use bay_core::UniFfiTag;
use bay_core::reading::{ReadingPage, ReadingProgress};
use bay_core::store::handle::BrowserStore;
use bay_core::store::model::{DownloadEvent, DownloadEventState};
use bay_core::store::{Action, StoreRevisions, TabUpdate};
use serde_json::{Value, json};

const SPACES: usize = 5;
const TABS: usize = 200;
const TICKS: usize = 100;

fn seed(dir: &std::path::Path) {
    let space = |n: usize| {
        if n == 0 {
            "personal".to_owned()
        } else {
            format!("space-{n}")
        }
    };
    let page =
        |kind: &str, n: usize| format!("https://{kind}{}.example/articles/{n}?ref=home", n % 500);
    let title = |kind: &str, n: usize| format!("{kind} {n}: a page with an ordinary title");
    let mut tree = serde_json::Map::new();
    let folders: Vec<String> = (0..50).map(|n| format!("folder-{n}")).collect();
    tree.insert(
        "bookmarks".into(),
        json!({"kind": "folder", "id": "bookmarks", "parentId": null, "title": "", "children": folders, "addedAt": 0}),
    );
    for f in 0..50 {
        let children: Vec<String> = (0..99).map(|n| format!("mark-{f}-{n}")).collect();
        for n in 0..99 {
            tree.insert(
                format!("mark-{f}-{n}"),
                json!({"kind": "url", "id": format!("mark-{f}-{n}"), "parentId": format!("folder-{f}"),
                    "title": title("Bookmark", f * 99 + n), "url": page("mark", f * 99 + n), "addedAt": n}),
            );
        }
        tree.insert(
            format!("folder-{f}"),
            json!({"kind": "folder", "id": format!("folder-{f}"), "parentId": "bookmarks",
                "title": format!("Folder {f}"), "children": children, "addedAt": f}),
        );
    }
    let sites: serde_json::Map<String, Value> = (0..50)
        .map(|n| {
            (
                format!("site{n}.example"),
                json!({"textSize": 110, "reader": true, "desktopMode": false, "blockOff": ["ads"]}),
            )
        })
        .collect();
    let icons: serde_json::Map<String, Value> = (0..500)
        .map(|n| {
            (
                format!("mark{n}.example"),
                format!("file:///var/mobile/Containers/Data/Application/icons/mark{n}.png").into(),
            )
        })
        .collect();
    let document = json!({
        "version": 2,
        "spaces": (0..SPACES).map(|n| json!({"id": space(n), "name": format!("Space {n}"), "color": "blue"})).collect::<Vec<_>>(),
        "activeSpaceId": "personal",
        "activeTabId": "tab-0",
        "tabs": (0..TABS).map(|n| json!({"id": format!("tab-{n}"), "url": page("tab", n), "title": title("Tab", n),
            "createdAt": n, "lastVisit": n, "spaceId": space(n % SPACES),
            "snapshot": format!("file:///var/mobile/Containers/Data/Application/snapshots/{n}.jpg")})).collect::<Vec<_>>(),
        "folders": (0..5).map(|n| json!({"id": format!("pins-{n}"), "name": format!("Pins {n}"), "spaceId": "personal"})).collect::<Vec<_>>(),
        "pinnedSites": (0..50).map(|n| json!({"id": format!("pin-{n}"), "url": page("pin", n), "title": title("Pin", n),
            "spaceId": "personal", "kind": "row", "folderId": format!("pins-{}", n % 5)})).collect::<Vec<_>>(),
        "history": (0..1000).map(|n| json!({"spaceId": "personal", "url": page("visit", n), "title": title("Visit", n),
            "lastVisit": n + 1, "visits": n % 9 + 1})).collect::<Vec<_>>(),
        "archive": (0..1000).map(|n| json!({"id": format!("old-{n}"), "url": page("old", n), "title": title("Closed", n),
            "createdAt": n, "lastVisit": n, "closedAt": n, "spaceId": "personal"})).collect::<Vec<_>>(),
        "downloads": (0..50).map(|n| json!({"id": format!("file-{n}"), "url": page("file", n), "filename": format!("file-{n}.zip"),
            "state": "finished", "received": 1000, "total": 1000, "startedAt": n,
            "path": format!("file:///var/mobile/Containers/Data/Application/Downloads/file-{n}.zip")})).collect::<Vec<_>>(),
        "favicons": icons,
        "bookmarks": {"personal": tree},
        "preferences": {"welcomed": true, "siteSettings": sites},
    });
    std::fs::write(dir.join("browser.json"), document.to_string()).unwrap();
}

/// What crossing to Swift or Kotlin and back takes on this side: the value written into the buffer they read.
fn cross<T: uniffi::Lower<UniFfiTag>>(value: T, crossed: &mut Crossed) {
    let mut bytes = Vec::new();
    T::write(value, &mut bytes);
    crossed.calls += 1;
    crossed.bytes += black_box(bytes).len();
}

#[derive(Default)]
struct Crossed {
    calls: usize,
    bytes: usize,
}

/// The reads `AppModel.refresh()` makes on iOS for the parts that moved. Android's makes the same ones without `side_tabs`.
fn refresh_moved(store: &BrowserStore, seen: &mut StoreRevisions, crossed: &mut Crossed) {
    let (now, before) = (store.revisions(), *seen);
    *seen = now;
    cross(now, crossed);
    if now.spaces != before.spaces {
        cross(store.spaces(), crossed);
    }
    let space = "personal".to_owned();
    if now.tabs != before.tabs {
        cross(store.active_space_id(), crossed);
        cross(store.showing_private(), crossed);
        cross(store.side_tabs(), crossed);
        cross(store.tabs(), crossed);
        cross(store.active_tab_id(), crossed);
        cross(store.private_tab_count(), crossed);
    }
    if now.preferences != before.preferences {
        cross(store.preferences(), crossed);
    }
    if now.downloads != before.downloads {
        cross(store.downloads(), crossed);
    }
    if now.pins != before.pins {
        cross(store.pinned_sites(space.clone()), crossed);
        cross(store.tab_pairs(space.clone()), crossed);
        cross(store.tab_groups(space.clone()), crossed);
        cross(store.pin_tabs(space.clone()), crossed);
        cross(store.folders(space.clone()), crossed);
    }
    if now.pins != before.pins || now.tabs != before.tabs || now.preferences != before.preferences {
        cross(store.pin_badges(space), crossed);
    }
    if now.favicons != before.favicons {
        cross(store.favicons(), crossed);
    }
}

/// The reads it made after every change before the parts were counted, for comparison.
fn refresh_everything(store: &BrowserStore, crossed: &mut Crossed) {
    cross(store.revision(), crossed);
    cross(store.spaces(), crossed);
    let space = store.active_space_id();
    cross(space.clone(), crossed);
    cross(store.showing_private(), crossed);
    cross(store.side_tabs(), crossed);
    cross(store.tabs(), crossed);
    cross(store.active_tab_id(), crossed);
    cross(store.preferences(), crossed);
    cross(store.downloads(), crossed);
    cross(store.pinned_sites(space.clone()), crossed);
    cross(store.tab_pairs(space.clone()), crossed);
    cross(store.tab_groups(space.clone()), crossed);
    cross(store.pin_tabs(space.clone()), crossed);
    cross(store.pin_badges(space.clone()), crossed);
    cross(store.folders(space), crossed);
    cross(store.favicons(), crossed);
    cross(store.private_tab_count(), crossed);
}

fn progress(tick: usize) -> Action {
    Action::Download {
        update: DownloadEvent {
            id: "live".into(),
            url: "https://files.example/live.zip".into(),
            filename: "live.zip".into(),
            state: if tick == 0 {
                DownloadEventState::Started
            } else {
                DownloadEventState::Progress
            },
            received: tick as i64,
            total: 1_000_000,
            path: None,
            error: None,
            waiting: None,
            private: false,
            profile: None,
        },
        now: 1,
    }
}

fn icon(tick: usize) -> Action {
    Action::Favicon {
        host: format!("fresh{tick}.example"),
        uri: Some(format!("file:///icons/fresh{tick}.png")),
    }
}

fn title(tick: usize) -> Action {
    Action::UpdateTab {
        id: "tab-7".into(),
        update: TabUpdate {
            title: Some(format!("Title {tick}")),
            ..Default::default()
        },
    }
}

fn open() -> (tempfile::TempDir, Arc<BrowserStore>) {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let store = BrowserStore::open(dir.path().to_str().unwrap().into(), "new".into(), 1);
    assert_eq!(store.tabs().len(), TABS);
    assert_eq!(store.favicons().len(), 500);
    assert_eq!(store.pinned_sites("personal".into()).len(), 50);
    (dir, store)
}

fn report(name: &str, started: Instant, runs: usize, crossed: &Crossed) {
    let each = started.elapsed().as_secs_f64() * 1e6 / runs as f64;
    let mut line = format!("{name:<46} {each:>10.1} µs each");
    if crossed.calls > 0 {
        write!(
            line,
            "  {:>5.1} calls  {:>9} bytes",
            crossed.calls as f64 / runs as f64,
            crossed.bytes / runs
        )
        .unwrap();
    }
    println!("{line}");
}

fn type_key(store: &BrowserStore, tick: usize) {
    const WORDS: [&str; 5] = ["b", "bo", "book", "bookm", "visit 9"];
    black_box(store.suggestions(WORDS[tick % 5].into(), Vec::new(), None, 2000.0, false));
}

#[test]
#[ignore = "a measurement"]
fn mobile_refresh_bench() {
    for (name, action) in [
        ("download tick", progress as fn(usize) -> Action),
        ("icon arrival", icon),
        ("tab title", title),
    ] {
        let (_dir, store) = open();
        store.dispatch(progress(0));
        let mut crossed = Crossed::default();
        let started = Instant::now();
        for tick in 1..=TICKS {
            assert!(store.dispatch(action(tick)));
            refresh_everything(&store, &mut crossed);
        }
        report(&format!("{name} + full refresh"), started, TICKS, &crossed);

        let (_dir, store) = open();
        store.dispatch(progress(0));
        let mut seen = store.revisions();
        let mut crossed = Crossed::default();
        let started = Instant::now();
        for tick in 1..=TICKS {
            assert!(store.dispatch(action(tick)));
            refresh_moved(&store, &mut seen, &mut crossed);
        }
        report(
            &format!("{name} + refresh of what moved"),
            started,
            TICKS,
            &crossed,
        );

        type_key(&store, 0);
        let mut typing = std::time::Duration::ZERO;
        for tick in 1..=TICKS {
            assert!(store.dispatch(action(TICKS + tick)));
            let started = Instant::now();
            type_key(&store, tick);
            typing += started.elapsed();
        }
        println!(
            "{:<46} {:>10.1} µs each",
            format!("keystroke after a {name}"),
            typing.as_secs_f64() * 1e6 / TICKS as f64
        );
    }
    let (_dir, store) = open();
    type_key(&store, 0);
    let started = Instant::now();
    for tick in 0..TICKS {
        type_key(&store, tick);
    }
    report(
        "keystroke, nothing changing",
        started,
        TICKS,
        &Crossed::default(),
    );
}

#[test]
#[ignore = "a measurement"]
fn mobile_refresh_scroll_bench() {
    const FRAMES: usize = 60;
    let (_dir, store) = open();
    let open: Vec<String> = (0..50).map(|n| format!("folder-{n}")).collect();
    let mut crossed = Crossed::default();
    let started = Instant::now();
    for _ in 0..FRAMES {
        cross(
            store.bookmark_tree_rows("personal".into(), open.clone()),
            &mut crossed,
        );
    }
    report(
        "bookmark rows, every folder open",
        started,
        FRAMES,
        &crossed,
    );

    let reading = ReadingProgress::new(String::new());
    let tabs = store.tabs();
    for (n, tab) in tabs.iter().enumerate() {
        let message = json!({"type": "reading", "url": tab.url, "entry": "a", "slot": 0, "article": true,
            "fraction": (n % 90 + 1) as f64 / 100.0, "paragraph": 3, "offset": 0.0});
        assert!(reading.observe("personal", &tab.id, &tab.url, false, &message.to_string()));
    }
    let started = Instant::now();
    for _ in 0..FRAMES {
        for tab in &tabs {
            black_box(reading.percent(&tab.id, &tab.url, tab.private, true));
        }
    }
    report(
        "reading percent, one tab at a time",
        started,
        FRAMES,
        &Crossed {
            calls: FRAMES * TABS,
            bytes: 0,
        },
    );
    let started = Instant::now();
    for _ in 0..FRAMES {
        let pages = tabs
            .iter()
            .map(|tab| ReadingPage {
                tab_id: tab.id.clone(),
                url: tab.url.clone(),
                private_tab: tab.private,
            })
            .collect();
        black_box(reading.percents(pages, true));
    }
    report(
        "reading percent, all tabs together",
        started,
        FRAMES,
        &Crossed {
            calls: FRAMES,
            bytes: 0,
        },
    );
}
