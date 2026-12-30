use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use bay_core::input::engines::built_in_engines;
use bay_core::input::search_history::SearchTemplates;
use bay_core::input::suggest::{SuggestEngine, SuggestOptions};
use bay_core::input::url::url_for_display;
use bay_core::sync::tab_search::{RemoteTab, RemoteTabs, tab_matches};
use bay_runtime::command_bar::{ROW_LIMIT, SourceFreshness, suggestion_source};
use bay_runtime::palette_start::palette_start_for;
use bay_state::store::{Clock, CreateWindow, HistoryEntry, NewTab, resolve_typed};
use bay_state::{Browser, JsNumber};

fn make_history(count: usize, now: f64) -> Vec<HistoryEntry> {
    let mut history = Vec::with_capacity(count);
    for i in 0..count {
        let url = if i % 3 == 0 {
            format!(
                "https://www.google.com/search?q=rust+async+runtime+topic+{i}&client=chrome&sclient=gws-wiz&source=hp&ei=ei_{i}&ved=0ahUKEwi_{i}&oq=rust+async+{i}&gs_lcrp=EgZjaHJvbWUyBggAEEUYOTIHCAEQABiABDIHCAIQABiABDIHCAMQABiABDIHCAQQABiABDIHCAUQABiABDIHCAYQABiABDIHCAcQABiABDIHCAgQABiABDIHCAkQABiABNIBCDIzNDVqMGo3qAIAsAIA&aqs=chrome.0.69i59j0i512l9.1234j0j7&uact=5&rlz=1C5CHFA_enUS1000&biw=1440"
            )
        } else if i % 17 == 0 {
            format!("https://xn--mnchen-3ya.example.de/articles/{i}?ref=nav")
        } else if i % 29 == 0 {
            format!("https://docs.example.org/caf%C3%A9/guide-{i}")
        } else {
            format!(
                "https://site-{}.example.com/section/{}/page-{i}?tab=overview",
                i % 120,
                i % 15
            )
        };
        history.push(HistoryEntry {
            url,
            title: format!("Page Title {i} - Example Documentation & Notes"),
            favicon: Some(format!("https://site-{}.example.com/favicon.ico", i % 120)),
            visits: JsNumber(((i % 25) + 1) as f64),
            last_visit: JsNumber(now - (i as f64) * 60_000.0),
            visit_times: None,
        });
    }
    history
}

fn make_browser(now: f64) -> (Browser, String, String) {
    let mut b = Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(now)));
    let window = b.create_window(CreateWindow::default());
    let space = b.windows[&window].space_id.clone();

    // 500 tabs
    for i in 0..500 {
        let id = b
            .new_tab(
                &window,
                NewTab {
                    url: Some(format!(
                        "https://tab-{}.example.org/workspace/item-{i}",
                        i % 80
                    )),
                    space_id: Some(space.clone()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let tab = &mut b.tabs[&id];
        tab.title = format!("Workspace Tab {i} · Project Dashboard");
        tab.last_active_at = JsNumber(now - (i as f64) * 1000.0);
    }

    // 5,000 history entries (33% realistic Google search URLs)
    let profile = b.engine_profile(&space);
    b.set_history_view(&profile, make_history(5_000, now));

    // 10,000 bookmarks
    let roots = b.bookmarks.engine_roots(&space, &profile);
    for i in 0..10_000 {
        let _ = b.add_bookmark(
            &space,
            &format!("https://bookmark-{}.example.net/docs/ref-{i}", i % 250),
            &format!("Bookmark Reference {i} - Rust & Systems Guide"),
            None,
            Some(&roots.other),
            None,
        );
    }
    (b, window, space)
}

fn make_synced_devices(now_ms: i64) -> Vec<RemoteTabs> {
    let names = [
        ("dev-mac", "MacBook Pro"),
        ("dev-phone", "iPhone"),
        ("dev-ipad", "iPad Air"),
    ];
    names
        .iter()
        .enumerate()
        .map(|(d, (id, name))| {
            let mut tabs = Vec::with_capacity(1_000);
            for i in 0..1_000 {
                let (url, title) = if i == 42 {
                    (
                        "https://docs.rs/gpui/latest/gpui/index.html".to_owned(),
                        if d == 1 {
                            "A chapter on Rust GPUI rendering".to_owned()
                        } else {
                            "GPUI documentation overview".to_owned()
                        },
                    )
                } else if i == 77 {
                    (
                        "https://café.example.jp/東京/guide".to_owned(),
                        "Café 東京 Travel Guide".to_owned(),
                    )
                } else {
                    (
                        format!(
                            "https://synced-{}.example.org/device-{d}/path/page-{i}?view=full",
                            i % 200
                        ),
                        format!("Synced Document {i} on {name} - Engineering Notes"),
                    )
                };
                tabs.push(RemoteTab {
                    url,
                    title,
                    active_ms: now_ms - ((i as i64) * 1_000) - (d as i64) * 10,
                    percent: (i % 90) + 1,
                });
            }
            RemoteTabs {
                device_id: (*id).to_owned(),
                name: (*name).to_owned(),
                last_seen_ms: now_ms - 5_000,
                tabs,
            }
        })
        .collect()
}

fn measure<T>(iters: usize, mut f: impl FnMut() -> T) -> Duration {
    black_box(f());
    let mut times = Vec::with_capacity(iters);
    for _ in 0..iters {
        let start = Instant::now();
        black_box(f());
        times.push(start.elapsed());
    }
    times.sort();
    times[times.len() / 2]
}

#[test]
#[ignore]
fn command_bar_perf_bench() {
    let now = 1_764_000_000_000.0;
    let now_ms = now as i64;
    let (mut b, window, space) = make_browser(now);
    let templates = SearchTemplates::new(built_in_engines());
    let history = b.history_of(&space).to_vec();
    let tabs: Vec<&bay_state::model::Tab> = b
        .tabs
        .values()
        .filter(|t| t.window_id == window && t.space_id == space)
        .collect();

    // 1a. SearchTemplates::recognize on 5,000 history entries
    let recognize_med = measure(15, || {
        let mut count = 0usize;
        for h in &history {
            if templates.recognize(&h.url).is_some() {
                count += 1;
            }
        }
        count
    });

    // 1b. SearchTemplates::is_search on 5,000 history entries
    let is_search_med = measure(15, || {
        let mut count = 0usize;
        for h in &history {
            if templates.is_search(&h.url) {
                count += 1;
            }
        }
        count
    });

    // 2. palette_start_for (⌘T open)
    let palette_start_med = measure(15, || {
        palette_start_for(
            &tabs,
            &history,
            "",
            &templates,
            bay_runtime::library::lists::tab_title,
        )
    });

    // 3a. url_for_display across 15,000 standard https:// URLs
    let plain_urls: Vec<String> = (0..15_000)
        .map(|i| format!("https://www.bookmark-{}.example.net/docs/ref-{i}", i % 250))
        .collect();
    let url_display_plain_med = measure(15, || {
        let mut total_len = 0usize;
        for u in &plain_urls {
            total_len += url_for_display(u).len();
        }
        total_len
    });

    // 3b. url_for_display across 15,000 realistic mixed URLs (including punycode IDN & app URLs)
    let urls: Vec<String> = history
        .iter()
        .map(|h| h.url.clone())
        .chain((0..10_000).map(|i| {
            if i % 500 == 0 {
                format!("bay://settings/section-{i}")
            } else if i % 500 == 1 {
                format!("chrome://history/{i}")
            } else if i % 500 == 2 {
                format!("https://xn--bcher-kva.example/book-{i}")
            } else {
                format!("https://www.bookmark-{}.example.net/docs/ref-{i}", i % 250)
            }
        }))
        .collect();
    let url_display_med = measure(15, || {
        let mut total_len = 0usize;
        for u in &urls {
            total_len += url_for_display(u).len();
        }
        total_len
    });

    // 3b. Bad condition: url_for_display across 15,000 mixed Unicode + IDN URLs
    let unicode_urls: Vec<String> = (0..15_000)
        .map(|i| {
            if i % 4 == 0 {
                format!("https://xn--bcher-kva.example.de/kapitel-{i}")
            } else if i % 4 == 1 {
                format!("https://café.example.jp/東京/page-{i}")
            } else if i % 4 == 2 {
                format!("about:settings/section-{i}")
            } else {
                format!("https://WWW.UPPERCASE-{}.EXAMPLE.ORG/path/{i}", i % 100)
            }
        })
        .collect();
    let url_display_unicode_med = measure(9, || {
        let mut total_len = 0usize;
        for u in &unicode_urls {
            total_len += url_for_display(u).len();
        }
        total_len
    });

    // 4. Cold suggestion_source + 1st keystroke
    let engine = b.settings.search_engine();
    let opts = SuggestOptions {
        limit: ROW_LIMIT,
        remote_limit: 8,
        pages_ahead: 8,
        now,
        engine: SuggestEngine {
            name: engine.name.clone(),
            url: engine.url.clone(),
        },
        website_first: true,
        remote: Vec::new(),
        current_tab_id: b.active_tab_id(&window, None),
        current_url: None,
        calculator_enabled: true,
    };
    let cold_build_med = measure(7, || {
        let src = suggestion_source(&b, &window);
        src.suggest("rust", &opts)
    });

    // 5a. Warm keystroke + Fresh stamp check under rapid unrelated background ticks
    let mut warm_src = suggestion_source(&b, &window);
    let _ = warm_src.suggest("r", &opts);
    let queries = [
        "r",
        "ru",
        "rus",
        "rust",
        "rust ",
        "rust a",
        "rust as",
        "rust asy",
        "rust asyn",
        "rust async",
    ];
    let typing_with_bg_ticks_med = measure(15, || {
        let mut count = 0usize;
        for (i, q) in queries.iter().enumerate() {
            // Simulate an unrelated background store tick (e.g. download/live UI state)
            b.window_ui
                .entry(window.clone())
                .or_default()
                .downloads_open = i % 2 == 0;
            match warm_src.freshness(&b, &window) {
                SourceFreshness::Fresh => {}
                SourceFreshness::TabsChanged => warm_src.refresh_tabs(&b, &window),
                SourceFreshness::Stale => warm_src = suggestion_source(&b, &window),
            }
            count += warm_src.suggest(q, &opts).items.len();
        }
        count
    });

    // 5b. Bad condition: background tab in SAME space mutating title mid-typing (TabsChanged partial refresh)
    let first_tab_id = b.tabs.keys().next().unwrap().clone();
    let mut tick_counter = 0usize;
    let tabs_changed_keystroke_med = measure(15, || {
        tick_counter += 1;
        b.tabs[&first_tab_id].title = format!("Updated Title {tick_counter}");
        match warm_src.freshness(&b, &window) {
            SourceFreshness::Fresh => {}
            SourceFreshness::TabsChanged => warm_src.refresh_tabs(&b, &window),
            SourceFreshness::Stale => warm_src = suggestion_source(&b, &window),
        }
        warm_src.suggest("rust", &opts).items.len()
    });

    // 6. Synced-Tab Search (3 devices x 1,000 tabs)
    let devices = make_synced_devices(now_ms);
    let synced_normal_med = measure(31, || tab_matches(&devices, "gpui", now_ms, true));
    let synced_miss_med = measure(31, || {
        tab_matches(&devices, "zzzznonexistent", now_ms, true)
    });
    let synced_cross_med = measure(31, || tab_matches(&devices, "chap macbook", now_ms, true));
    let synced_device_med = measure(31, || tab_matches(&devices, "iphone", now_ms, true));
    let synced_unicode_med = measure(31, || tab_matches(&devices, "café 東京", now_ms, true));

    println!("=== COMMAND BAR PERF BENCH (--profile app) ===");
    println!(
        "1a. SearchTemplates::recognize (5k history):       {:>8.3} ms",
        recognize_med.as_secs_f64() * 1000.0
    );
    println!(
        "1b. SearchTemplates::is_search (5k history):       {:>8.3} ms",
        is_search_med.as_secs_f64() * 1000.0
    );
    println!(
        "2.  palette_start_for (⌘T open, 5k hist, 500 tab): {:>8.3} ms",
        palette_start_med.as_secs_f64() * 1000.0
    );
    println!(
        "3a. url_for_display (15k standard https URLs):     {:>8.3} ms",
        url_display_plain_med.as_secs_f64() * 1000.0
    );
    println!(
        "3b. url_for_display (15k realistic mixed URLs):    {:>8.3} ms",
        url_display_med.as_secs_f64() * 1000.0
    );
    println!(
        "3c. url_for_display (15k Unicode/IDN/about URLs):  {:>8.3} ms",
        url_display_unicode_med.as_secs_f64() * 1000.0
    );
    println!(
        "4.  Cold suggestion_source + 1st keystroke:        {:>8.3} ms",
        cold_build_med.as_secs_f64() * 1000.0
    );
    println!(
        "5a. 10 keystrokes w/ bg ticks (per keystroke):     {:>8.3} ms (total {:>6.3} ms)",
        typing_with_bg_ticks_med.as_secs_f64() * 1000.0 / queries.len() as f64,
        typing_with_bg_ticks_med.as_secs_f64() * 1000.0
    );
    println!(
        "5b. Keystroke w/ same-space tab title mutation:    {:>8.3} ms",
        tabs_changed_keystroke_med.as_secs_f64() * 1000.0
    );
    println!(
        "6a. tab_matches normal ('gpui', 3x1k tabs):        {:>8.3} ms",
        synced_normal_med.as_secs_f64() * 1000.0
    );
    println!(
        "6b. tab_matches miss ('zzzz...', 3x1k tabs):       {:>8.3} ms",
        synced_miss_med.as_secs_f64() * 1000.0
    );
    println!(
        "6c. tab_matches cross-dev ('chap macbook'):        {:>8.3} ms",
        synced_cross_med.as_secs_f64() * 1000.0
    );
    println!(
        "6d. tab_matches device-only ('iphone'):            {:>8.3} ms",
        synced_device_med.as_secs_f64() * 1000.0
    );
    println!(
        "6e. tab_matches unicode ('café 東京'):              {:>8.3} ms",
        synced_unicode_med.as_secs_f64() * 1000.0
    );
}
