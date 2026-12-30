//! components/pages/HistoryPage.tsx's list and PageLayout.tsx's labels.

use bay_runtime::history_page::{
    DateStyle, HistoryItem, ListKey, day_start, edited_label, host_label, list_items,
    matches_query, moment_label, site_beside, time_label,
};
use bay_state::number::JsNumber;
use bay_state::store::HistoryEntry;
use chrono::{Local, TimeZone};

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> f64 {
    Local
        .with_ymd_and_hms(y, m, d, h, min, 0)
        .unwrap()
        .timestamp_millis() as f64
}

fn entry(url: &str, title: &str, when: f64) -> HistoryEntry {
    HistoryEntry {
        url: url.into(),
        title: title.into(),
        favicon: None,
        visits: JsNumber(1.),
        last_visit: JsNumber(when),
        visit_times: None,
    }
}

#[test]
fn pages_group_under_their_day_newest_first() {
    let now = at(2026, 11, 29, 21, 0);
    let history = [
        entry("https://a.com/", "A", at(2026, 11, 29, 20, 5)),
        entry("https://b.com/", "B", at(2026, 11, 29, 9, 0)),
        entry("https://c.com/", "Cats", at(2026, 11, 28, 23, 59)),
        entry("https://d.com/", "D", at(2026, 11, 20, 12, 0)),
        entry("https://e.com/", "E", at(2025, 12, 31, 12, 0)),
    ];
    let items = list_items(&history, "", now, DateStyle::default());
    let labels: Vec<String> = items
        .iter()
        .map(|i| match i {
            HistoryItem::Day { label, .. } => label.clone(),
            HistoryItem::Page {
                url, first, last, ..
            } => format!("{url} {first} {last}"),
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Today \u{2013} Sunday, November 29",
            "https://a.com/ true false",
            "https://b.com/ false true",
            "Yesterday \u{2013} Saturday, November 28",
            "https://c.com/ true true",
            "Friday, November 20",
            "https://d.com/ true true",
            "Wednesday, December 31, 2025",
            "https://e.com/ true true",
        ]
    );
    assert_eq!(
        list_items(&history, "cat", now, DateStyle::default()).len(),
        2,
        "a day and its one match"
    );
}

#[test]
fn a_rows_place_leads_to_its_entry_whatever_is_searched() {
    let now = at(2026, 11, 29, 21, 0);
    let mut seed = 42_u32;
    let history: Vec<_> = (0..5_000)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            entry(
                &format!("https://site{}.com/{i}", seed % 37),
                &format!("Page {i}"),
                now - f64::from(i) * 1_700_000.,
            )
        })
        .collect();
    let mut browser =
        bay_state::Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
    let profile = browser.engine_profiles()[0].clone();
    let space = browser.settings.default_space_id().to_owned();
    browser.set_history_view(&profile, history);
    let style = DateStyle::default();
    let mut previous = ListKey::new(browser.history_revision(&space), "", now, style);
    for (frame, query) in [
        "",
        "",
        "s",
        "si",
        "site",
        "site3",
        "site3 page 29",
        "4999",
        "nothing",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        browser.apply_history_change(
            &profile,
            &bay_state::store::HistoryChange::Visit {
                url: format!("https://new.example/{frame}"),
                title: "New".into(),
                visits: 1.,
                at: now + frame as f64,
            },
        );
        let key = ListKey::new(browser.history_revision(&space), query, now, style);
        assert_ne!(key, previous);
        previous = key;
        let history = browser.history_of(&space);
        assert_eq!(history.len(), 5_000);
        let items = list_items(history, query, now, style);
        let listed = items.iter().filter_map(|item| match item {
            HistoryItem::Page { url, entry, .. } => {
                assert_eq!(history[*entry].url, *url);
                Some(&history[*entry])
            }
            HistoryItem::Day { .. } => None,
        });
        let matches = history
            .iter()
            .filter(|h| matches_query(query, &[&h.title, &h.url]));
        assert!(listed.eq(matches), "{query}");
    }
}

#[test]
fn a_list_is_made_again_only_when_it_would_differ() {
    let evening = at(2026, 11, 29, 21, 0);
    let key = |query: &str, now| ListKey::new(7, query, now, DateStyle::default());
    let kept = key("", evening);
    let mut made = 0;
    for frame in 0..600 {
        made += usize::from(key("", evening + f64::from(frame) * 16.) != kept);
    }
    assert_eq!(made, 0, "ten seconds of frames");
    assert_eq!(key("", at(2026, 11, 29, 0, 0)), kept);
    assert_eq!(key("", at(2026, 11, 29, 23, 59)), kept);

    assert_ne!(key("", at(2026, 11, 30, 0, 0)), kept, "today is yesterday");
    assert_ne!(key("c", evening), kept);
    assert_ne!(ListKey::new(8, "", evening, DateStyle::default()), kept);
    assert_ne!(ListKey::new(7, "", evening, DAY_FIRST), kept);
}

const DAY_FIRST: DateStyle = DateStyle {
    day_first: true,
    hours_24: true,
};

#[test]
fn a_moment_reads_by_how_long_ago_it_was() {
    let now = at(2026, 12, 24, 11, 0);
    let label = |when| moment_label(when, now, DateStyle::default());
    assert_eq!(label(at(2026, 12, 24, 10, 50)), "Today, 10:50 AM");
    assert_eq!(label(at(2026, 12, 23, 16, 12)), "Yesterday, 4:12 PM");
    assert_eq!(label(at(2026, 12, 22, 9, 0)), "Tue, Dec 22");
    assert_eq!(label(at(2025, 12, 24, 9, 0)), "Dec 24, 2025");
    let edited = |when| edited_label(when, now, DateStyle::default());
    assert_eq!(edited(at(2026, 12, 24, 0, 0)), "Edited today");
    assert_eq!(edited(at(2026, 12, 23, 23, 59)), "Edited yesterday");
    assert_eq!(edited(at(2026, 12, 22, 9, 0)), "Edited Tue, Dec 22");
}

#[test]
fn every_date_follows_the_systems_order_and_hours() {
    let now = at(2026, 12, 24, 11, 0);
    let label = |when| moment_label(when, now, DAY_FIRST);
    assert_eq!(label(at(2026, 12, 23, 16, 12)), "Yesterday, 16:12");
    assert_eq!(label(at(2026, 12, 24, 0, 7)), "Today, 00:07");
    assert_eq!(label(at(2026, 12, 22, 9, 0)), "Tue, 22 Dec");
    assert_eq!(label(at(2025, 12, 24, 9, 0)), "24 Dec 2025");
    let heading = |when| {
        let items = list_items(&[entry("https://a.com/", "A", when)], "", now, DAY_FIRST);
        match &items[0] {
            HistoryItem::Day { label, .. } => label.clone(),
            HistoryItem::Page { .. } => unreachable!("a day comes first"),
        }
    };
    assert_eq!(heading(at(2026, 12, 22, 9, 0)), "Tuesday, 22 December");
    assert_eq!(
        heading(at(2025, 12, 31, 9, 0)),
        "Wednesday, 31 December 2025"
    );
}

#[test]
fn the_date_style_is_read_from_how_the_system_writes() {
    let read = |date: &'static str, both: &'static str| {
        let style = DateStyle::of(|_, time| Some(if time { both } else { date }.to_owned()));
        (style.day_first, style.hours_24)
    };
    assert_eq!(
        read("11/22/2001", "11/22/2001, 3:04:05\u{202f}PM"),
        (false, false)
    );
    assert_eq!(
        read("22/11/2001", "22/11/2001, 3:04:05\u{202f}pm"),
        (true, false)
    );
    assert_eq!(read("22.11.2001", "22.11.2001, 15:04:05"), (true, true));
    assert_eq!(read("2001-11-22", "2001-11-22 15:04:05"), (false, true));
    assert_eq!(DateStyle::of(|_, _| None), DateStyle::default());
}

#[test]
fn labels_read_as_the_page_writes_them() {
    let time = |when| time_label(when, DateStyle::default());
    assert_eq!(time(at(2026, 11, 29, 0, 7)), "12:07 AM");
    assert_eq!(time(at(2026, 11, 29, 21, 5)), "9:05 PM");
    assert_eq!(
        day_start(at(2026, 11, 29, 15, 0)),
        at(2026, 11, 29, 0, 0) as i64
    );
    assert_eq!(host_label("https://www.Example.com:8080/x"), "example.com");
    assert_eq!(host_label("http://[::1]:3000/"), "[::1]");
    assert_eq!(host_label("not a url"), "not a url");
    assert!(!matches_query(
        "exa  zzz",
        &["Example", "https://example.com"]
    ));
    assert!(matches_query(
        "exam com",
        &["Example", "https://example.com"]
    ));
}

#[test]
fn a_title_that_says_its_site_isnt_followed_by_it() {
    let url = "https://www.example.com/a";
    assert_eq!(site_beside("Cats", url).as_deref(), Some("example.com"));
    for title in ["example.com", "www.example.com", "Example.com", url] {
        assert_eq!(site_beside(title, url), None, "{title}");
    }
    assert_eq!(site_beside("History", "bay://history"), None);
    assert_eq!(site_beside("Cats", ""), None);
}

#[test]
fn clearing_takes_the_range_and_the_kinds_asked_for() {
    use bay_runtime::history_page::clear_plan;
    let now = 1_764_000_000_000.;
    assert_eq!(
        clear_plan("default", "hour", now, true, false),
        (Some(now - 3_600_000.), vec!["history"])
    );
    assert_eq!(
        clear_plan("default", "all", now, true, true),
        (None, vec!["history", "siteData", "cache"])
    );
    assert_eq!(
        clear_plan("default", "week", now, false, true).1,
        vec!["siteData", "cache"]
    );
    assert!(
        clear_plan("incognito:w1", "all", now, true, true)
            .1
            .is_empty(),
        "a private space's data goes with it"
    );
}

#[test]
fn a_failed_clear_says_what_went_and_what_stayed() {
    use bay_runtime::history_page::clear_failed;
    let failed = |kinds: &[&str]| kinds.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        clear_failed(true, &failed(&["history", "cache"])),
        "Bay’s history was cleared, but not everything else. Still there: the engine’s history, cached files. Try again."
    );
    assert_eq!(
        clear_failed(false, &failed(&["siteData"])),
        "Not everything could be cleared. Still there: cookies and site data. Try again."
    );
}

#[test]
fn a_sites_letter_is_its_names_and_numeric_hosts_have_none() {
    use bay_runtime::tab_icon::host_initial;
    assert_eq!(host_initial("https://www.example.com/a"), "E");
    assert_eq!(host_initial("HTTPS://user:secret@example.com:443/"), "E");
    assert_eq!(host_initial("ftp://files.example.com/"), "F");
    assert_eq!(host_initial("https://web.telegram.org/a"), "T");
    assert_eq!(host_initial("https://app.com/"), "A");
    for url in [
        "https://127.0.0.1/",
        "http://[::1]/",
        "bay://library",
        "file:///tmp/a",
        "",
    ] {
        assert!(host_initial(url).is_empty(), "{url}");
    }
}

#[test]
fn visits_share_a_day_even_when_santiago_skips_midnight() {
    let morning = at(2024, 9, 8, 8, 0);
    let evening = at(2024, 9, 8, 18, 0);
    assert_eq!(day_start(morning), day_start(evening));
    assert!(day_start(morning) < morning as i64);
}
