//! components/pages/HistoryPage.tsx's list and PageLayout.tsx's labels.

use bay_runtime::history_page::{
    HistoryItem, day_label, day_start, host_label, list_items, matches_query, time_label,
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
    ];
    let items = list_items(&history, "", now);
    let labels: Vec<String> = items
        .iter()
        .map(|i| match i {
            HistoryItem::Day { label, .. } => label.clone(),
            HistoryItem::Page { url, first, last } => format!("{url} {first} {last}"),
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Today \u{2013} Sunday, November 29, 2026",
            "https://a.com/ true false",
            "https://b.com/ false true",
            "Yesterday \u{2013} Saturday, November 28, 2026",
            "https://c.com/ true true",
            "Friday, November 20, 2026",
            "https://d.com/ true true",
        ]
    );
    assert_eq!(
        list_items(&history, "cat", now).len(),
        2,
        "a day and its one match"
    );
}

#[test]
fn labels_read_as_the_page_writes_them() {
    assert_eq!(time_label(at(2026, 11, 29, 0, 7)), "12:07 AM");
    assert_eq!(time_label(at(2026, 11, 29, 21, 5)), "9:05 PM");
    assert_eq!(
        day_start(at(2026, 11, 29, 15, 0)),
        at(2026, 11, 29, 0, 0) as i64
    );
    assert_eq!(
        day_label(day_start(at(2026, 1, 2, 3, 0)), at(2026, 11, 29, 1, 0)),
        "Friday, January 2, 2026"
    );
    assert_eq!(host_label("https://www.Example.com:8080/x"), "example.com");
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
    assert!(clear_failed(true, true).contains("all the selected browsing data"));
    assert!(clear_failed(true, false).contains("engine's history"));
    assert!(clear_failed(false, true).starts_with("Cookies, site data"));
}

#[test]
fn favicon_initial_uses_the_displayed_host_and_skips_numeric_hosts() {
    use bay_runtime::history_page::favicon_initial;
    assert_eq!(favicon_initial("https://www.example.com/a"), "E");
    assert_eq!(favicon_initial("HTTPS://user:secret@example.com:443/"), "E");
    assert_eq!(favicon_initial("ftp://files.example.com/"), "F");
    for url in [
        "https://127.0.0.1/",
        "http://[::1]/",
        "bay://library",
        "file:///tmp/a",
        "",
    ] {
        assert!(favicon_initial(url).is_empty(), "{url}");
    }
}
