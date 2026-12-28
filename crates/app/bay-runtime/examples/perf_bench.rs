//! Repeatable micro-benchmark suite for Bay's shared desktop state & runtime hot paths
//! (500 tabs, 20 groups, 10 folders, 1,000 bookmarks, 5,000 history entries).
//!
//! Run with:
//! `cargo run --profile app -p bay-runtime --example perf_bench`

use std::hint::black_box;
use std::time::Instant;

use bay_runtime::bar_actions::{bar_actions, match_actions};
use bay_runtime::bookmark_sync::BookmarkSync;
use bay_runtime::chrome_tabs::Strips;
use bay_runtime::history_page::{list_items, matches_query};
use bay_runtime::live_doc::MeetingGroups;
use bay_runtime::meeting_groups::{Seen, follow as meeting_follow, tabs_moved};
use bay_runtime::menu_lists::bookmark_menus;
use bay_runtime::page_engines::PageEngines;
use bay_runtime::pages::Pages;
use bay_runtime::palette_start::palette_start;
use bay_runtime::saver::Saver;
use bay_runtime::sidebar::sidebar_layout;
use bay_runtime::sidebar_drag::Motion as DragMotion;
use bay_runtime::sidebar_rows::Rows;
use bay_runtime::site::developer::Developer;
use bay_runtime::tidy_tabs::TidyTabs;
use bay_state::store::{
    CreateWindow, HistoryChange, HistoryEntry, LivePatch, NewTab, TabPatch, TabPlacement,
    resolve_typed,
};
use bay_state::{Browser, DataDir, JsNumber, Session};
use serde_json::json;

fn bench<F: FnMut()>(name: &str, iters: usize, mut f: F) {
    for _ in 0..iters.clamp(1, 5) {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed = start.elapsed();
    let per_iter_us = elapsed.as_secs_f64() * 1_000_000.0 / iters as f64;
    println!(
        "{name:<48} {:>10.2} us/op  ({iters} iters, {:.2} ms total)",
        per_iter_us,
        elapsed.as_secs_f64() * 1000.0
    );
}

fn build_seeded_browser() -> (Browser, String, String, Vec<String>) {
    let mut b = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
    let w = b.create_window(CreateWindow::default());
    let s1 = b.windows[&w].space_id.clone();
    let _s2 = b.create_space("Work", Some("#3366ff"), None, None, None);
    let _s3 = b.create_space("Personal", Some("#22aa66"), None, None, None);
    b.update_settings(
        json!({ "tidyTabs": true, "autoGroupMeetingTabs": true })
            .as_object()
            .unwrap()
            .clone(),
    );

    // 500 tabs: 10 pinned, 490 regular (some in 20 groups, some in 10 pinned folders, some dupes)
    let mut tab_ids = Vec::with_capacity(500);
    for i in 0..500usize {
        let url = if i % 40 == 0 {
            format!("https://duplicate.example.com/page/{}", i % 10)
        } else {
            format!("https://site{}.example.com/section/item-{i}", i % 80)
        };
        let id = b
            .new_tab(
                &w,
                NewTab {
                    url: Some(url),
                    pinned: Some(i < 10),
                    background: i > 0,
                    ..Default::default()
                },
            )
            .expect("tab created");
        b.update_tab(
            &id,
            TabPatch {
                title: Some(format!("Tab {i} — Documentation & Benchmark Page")),
                ..Default::default()
            },
            Some(LivePatch {
                is_loading: Some(false),
                progress: Some(1.0),
                ..Default::default()
            }),
        );
        tab_ids.push(id);
    }

    // 20 groups of 8 tabs each
    for g in 0..20usize {
        let start = 10 + g * 8;
        let members = tab_ids[start..start + 8].to_vec();
        let _ = b.create_group(
            &members,
            Some(&format!("Group {g}")),
            None,
            Some("blue".into()),
        );
    }

    // 10 pinned folders with 5 pinned rows each
    for f in 0..10usize {
        let start = 170 + f * 5;
        let _ = b.new_pinned_folder(
            &w,
            &tab_ids[start..start + 5],
            &format!("Folder {f}"),
            None,
            Some(&s1),
            None,
        );
    }

    // 1,000 bookmarks in 10 folders
    let tops: Vec<String> = (0..10)
        .map(|i| b.add_bookmark_folder(&s1, &format!("Top {i}"), None, None))
        .collect();
    for i in 0..1000usize {
        let folder = &tops[i % tops.len()];
        b.add_bookmark(
            &s1,
            &format!("https://docs.example.com/bookmark/{i}"),
            &format!("Bookmark Entry {i}"),
            None,
            Some(folder),
            None,
        );
    }

    // 5,000 history entries
    let base_ms = 1_760_000_000_000.0;
    let history: Vec<HistoryEntry> = (0..5000usize)
        .map(|i| HistoryEntry {
            url: format!("https://host{}.example.com/article/{i}", i % 200),
            title: format!("Article {i} about Rust GPUI performance optimization"),
            favicon: None,
            last_visit: JsNumber(base_ms - (i as f64) * 900_000.0),
            visits: JsNumber(((i % 12) + 1) as f64),
            visit_times: None,
        })
        .collect();
    let profile = b.engine_profile(&s1);
    b.set_history_view(&profile, history);

    (b, w, s1, tab_ids)
}

fn main() {
    let (mut b, w, s1, tab_ids) = build_seeded_browser();
    if std::env::args().any(|arg| arg == "--developer-startup") {
        println!(
            "Developer inline storage: {} bytes",
            std::mem::size_of::<Developer>()
        );
        bench(
            "Developer startup (ordinary restored workspace)",
            100_000,
            || {
                let mut developer = Developer::default();
                black_box(developer.follow(black_box(&b)));
                black_box(developer);
            },
        );
        return;
    }
    let active = b.active_tab_id(&w, None).unwrap();
    let now = 1_760_000_000_000.0;

    println!("=== Bay Shared Desktop Rust Perf Bench (500 tabs, 1000 bookmarks, 5000 history) ===");

    // 1. record_sidebar_edit (1 tab edit among 500 tabs)
    let target_tab = tab_ids[300].clone();
    bench("1. record_sidebar_edit (1 tab edit / 500 tabs)", 20, || {
        b.record_sidebar_edit(Some(&w), |b| {
            b.update_tab(
                &target_tab,
                TabPatch {
                    custom_title: Some(Some("Renamed Tab".into())),
                    ..Default::default()
                },
                None,
            );
        });
        b.record_sidebar_edit(Some(&w), |b| {
            b.update_tab(
                &target_tab,
                TabPatch {
                    custom_title: Some(None),
                    ..Default::default()
                },
                None,
            );
        });
    });

    // 2a. Bookmarks::is_bookmarked (called per command-bar keystroke)
    let check_url = "https://docs.example.com/bookmark/777";
    bench("2a. Bookmarks::is_bookmarked (1000 bookmarks)", 200, || {
        black_box(b.bookmarks.is_bookmarked(&s1, check_url));
    });

    // 2b. BookmarkSync::jobs (called per store change, steady state)
    let mut bsync = BookmarkSync::default();
    bsync.start(&mut b, None);
    let _ = bsync.jobs(&b);
    bench("2b. BookmarkSync::jobs steady (1000 bmarks)", 200, || {
        black_box(bsync.jobs(&b));
    });

    // 2c. bookmark_menus (1000 bookmarks)
    bench("2c. bookmark_menus build (1000 bookmarks)", 50, || {
        black_box(bookmark_menus(&b, &w));
    });

    // 3a. has_clearable_tabs (called per sidebar frame!)
    bench("3a. has_clearable_tabs (500 tabs)", 100, || {
        black_box(b.has_clearable_tabs(&w, Some(&s1)));
    });

    // 3b. TidyTabs::offered (called per sidebar frame!)
    let tidy = TidyTabs::default();
    bench("3b. TidyTabs::offered (500 tabs)", 100, || {
        black_box(tidy.offered(&b, &w, &s1));
    });

    // 4a. sidebar_layout (500 tabs)
    bench("4a. sidebar_layout build (500 tabs)", 100, || {
        black_box(sidebar_layout(&b, &w, Some(&s1), 216.0, false));
    });

    // 4b. sidebar_rows::Rows::sample + DragMotion::apply (500 tabs, per frame)
    let layout = sidebar_layout(&b, &w, Some(&s1), 216.0, false);
    let mut rows = Rows::default();
    let drag_motion = DragMotion::default();
    let mut frames = rows.sample(&b, &w, &layout, 1000.0, false);
    bench(
        "4b. Rows::sample + DragMotion::apply (500 tabs)",
        50,
        || {
            frames = rows.sample(&b, &w, &layout, 2000.0, false);
            drag_motion.apply(&mut frames, 2000.0);
            black_box(frames.len());
        },
    );

    // 5a. Developer::follow (per store change, 500 live tabs, empty developerSites)
    let mut dev = Developer::default();
    let _ = dev.follow(&b);
    bench("5a. Developer::follow (500 live tabs)", 200, || {
        black_box(dev.follow(&b));
    });

    // 5b. chrome_tabs::Strips::commands (per store change, 500 tabs)
    let mut strips = Strips::default();
    let strip_tabs: Vec<serde_json::Value> = tab_ids
        .iter()
        .enumerate()
        .map(|(idx, id)| {
            json!({
                "key": id,
                "browser": 1,
                "index": idx,
                "active": *id == active,
                "pinned": idx < 10,
            })
        })
        .collect();
    let profile = b.engine_profile(&s1);
    strips.receive(
        &mut b,
        json!({
            "rev": 1,
            "strips": [{
                "strip": 1,
                "appWindow": w,
                "profile": profile,
                "tabs": strip_tabs,
                "groups": [],
            }]
        }),
    );
    bench("5b. chrome_tabs::Strips::commands (500 tabs)", 50, || {
        black_box(strips.commands(&b));
    });

    // 5c. meeting_groups::tabs_moved + follow (500 tabs)
    let mut mg = MeetingGroups::default();
    let mut mg_seen: Option<Seen> = None;
    let _ = meeting_follow(&mut b, &mut mg, &mut mg_seen, &[], false);
    bench("5c. meeting_groups::tabs_moved (500 tabs)", 200, || {
        black_box(tabs_moved(&b, mg_seen.as_ref()));
    });
    bench("5d. meeting_groups::follow on 1 url change", 50, || {
        b.update_tab(
            &target_tab,
            TabPatch {
                url: Some("https://updated.example.com/a".into()),
                ..Default::default()
            },
            None,
        );
        black_box(meeting_follow(&mut b, &mut mg, &mut mg_seen, &[], false));
        b.update_tab(
            &target_tab,
            TabPatch {
                url: Some("https://updated.example.com/b".into()),
                ..Default::default()
            },
            None,
        );
        black_box(meeting_follow(&mut b, &mut mg, &mut mg_seen, &[], false));
    });

    // 5e. Pages::plan (500 tabs)
    let mut pages = Pages::default();
    let ready = |_: &str| true;
    let _ = pages.plan(&b, false, &ready);
    bench("5e. Pages::plan steady (500 tabs)", 100, || {
        black_box(pages.plan(&b, false, &ready));
    });

    // 5f. PageEngines::follow (500 tabs)
    let mut page_engines = PageEngines::default();
    let live_set = std::collections::HashSet::new();
    let _ = page_engines.follow(&mut b, &ready, live_set.clone());
    bench("5f. PageEngines::follow steady (500 tabs)", 200, || {
        black_box(page_engines.follow(&mut b, &ready, live_set.clone()));
    });

    // 6. Saver::save no-op after ephemeral change (500 tabs)
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = DataDir::new(tmp.path().to_path_buf());
    let mut saver = Saver::new(data_dir.clone());
    let _ = saver.flush(&b);
    bench("6. Saver::save after no persisted change", 20, || {
        saver.changed(&b);
        let _ = black_box(saver.flush(&b));
    });

    // 7a. Command bar typing: search_engine + bar_actions + match_actions
    bench("7a. Command bar keystroke (actions+engine)", 200, || {
        let _e = black_box(b.settings.search_engine());
        let acts = bar_actions(&b, &w, false, |_| true);
        let matches = match_actions("split tab", &acts, 20);
        assert!(!matches.is_empty());
        black_box(matches);
    });

    // 7b. palette_start (500 tabs + 5000 history)
    let space_tabs: Vec<&bay_state::model::Tab> = b
        .view_tab_ids(&w, Some(&s1))
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .collect();
    let hist = b.history_of(&s1);
    bench("7b. palette_start (500 tabs, 5000 history)", 30, || {
        black_box(palette_start(&space_tabs, hist, &active, |t| {
            t.title.clone()
        }));
    });

    // 8a. apply_history_change (Visit on 5000 entries)
    let mut visit_ts = now + 10_000.0;
    bench("8a. apply_history_change Visit (5000 hist)", 50, || {
        visit_ts += 1000.0;
        b.apply_history_change(
            &profile,
            &HistoryChange::Visit {
                url: "https://host5.example.com/article/2500".into(),
                title: "Updated Title".into(),
                at: visit_ts,
                visits: 15.0,
            },
        );
    });

    // 8b-8d. history_page::list_items search (5000 entries)
    let hist_for_search = b.history_of(&s1).to_vec();
    bench("8b. history_page::list_items search (5000)", 30, || {
        black_box(list_items(
            &hist_for_search,
            "rust gpui",
            now,
            Default::default(),
        ));
    });
    bench("8c. history_page::list_items empty (5000)", 30, || {
        black_box(list_items(&hist_for_search, "", now, Default::default()));
    });
    bench("8d. matches_query x5000", 30, || {
        let mut hits = 0usize;
        for h in &hist_for_search {
            if matches_query("rust performance", &[&h.title, &h.url]) {
                hits += 1;
            }
        }
        black_box(hits);
    });

    // 9a. place_tabs (move 1 tab among 500)
    let move_tab = tab_ids[400].clone();
    let before_tab = tab_ids[250].clone();
    bench("9a. place_tabs (move 1 tab / 500 tabs)", 50, || {
        b.place_tabs(
            std::slice::from_ref(&move_tab),
            TabPlacement {
                pinned: false,
                row: Some(false),
                before_id: Some(before_tab.clone()),
                group_id: None,
                folder_id: None,
            },
        );
    });

    // 9b. Session::read + Browser::hydrate (500 tabs startup)
    bench("9b. Session::read + hydrate startup (500 tabs)", 20, || {
        let (s, _) = Session::read(&data_dir, now).unwrap().unwrap();
        let mut fresh = Browser::new(resolve_typed, bay_runtime::clock::now_ms);
        fresh.hydrate(s, true);
        black_box(fresh.tabs.len());
    });

    // 9c. window_title (called twice per store change)
    bench("9c. window_title (500 tabs)", 1000, || {
        black_box(b.window_title(&w));
    });

    // 9d. close_tab + reopen (O(N^2) successor check!)
    bench("9d. close_tab + new_tab (500 tabs)", 50, || {
        let id = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://ephemeral.example.com/x".into()),
                    background: false,
                    ..Default::default()
                },
            )
            .unwrap();
        b.close_tab(&id);
    });
}
