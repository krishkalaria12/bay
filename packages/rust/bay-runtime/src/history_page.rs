//! The History page's list (components/pages/HistoryPage.tsx, PageLayout.tsx): the space's pages that match the
//! search, newest first under a header for each day, and the labels the rows show. Days and times are the Mac's own
//! (local time).

use bay_state::store::HistoryEntry;
use chrono::{Datelike, Local, TimeZone, Timelike};

/// A row of the list: a day's header, or a page (`first` and `last` round its group's corners).
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryItem {
    Day {
        start: i64,
        label: String,
    },
    Page {
        url: String,
        first: bool,
        last: bool,
    },
}

impl HistoryItem {
    pub fn key(&self) -> String {
        match self {
            Self::Day { start, .. } => format!("d{start}"),
            Self::Page { url, .. } => url.clone(),
        }
    }
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn local(ms: f64) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .unwrap_or_else(Local::now)
}

/// The local midnight the moment falls in, in ms (dayStart).
pub fn day_start(ms: f64) -> i64 {
    let d = local(ms);
    Local
        .with_ymd_and_hms(d.year(), d.month(), d.day(), 0, 0, 0)
        .earliest()
        .map_or(ms as i64, |m| m.timestamp_millis())
}

/// "Today – Saturday, November 29, 2026", "Yesterday – …", or the date (dayLabel).
pub fn day_label(start: i64, now: f64) -> String {
    let d = local(start as f64);
    let full = format!(
        "{}, {} {}, {}",
        DAYS[d.weekday().num_days_from_sunday() as usize],
        MONTHS[d.month0() as usize],
        d.day(),
        d.year()
    );
    let today = day_start(now);
    if start == today {
        format!("Today \u{2013} {full}")
    } else if start == day_start(today as f64 - 1.) {
        format!("Yesterday \u{2013} {full}")
    } else {
        full
    }
}

/// "9:05 PM" (timeLabel).
pub fn time_label(ms: f64) -> String {
    let d = local(ms);
    let h = d.hour();
    format!(
        "{}:{:02} {}",
        if h.is_multiple_of(12) { 12 } else { h % 12 },
        d.minute(),
        if h < 12 { "AM" } else { "PM" }
    )
}

/// The site a row names: the app page's own name, else the host as shown, without www (hostLabel).
pub fn host_label(url: &str) -> String {
    if let Some(app) = bay_core::input::app_urls::app_url_origin(url) {
        return app;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let valid_scheme = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    if !valid_scheme || host.is_empty() {
        return url.to_owned();
    }
    let shown = bay_core::input::idn::display_host(&host.to_ascii_lowercase());
    shown.strip_prefix("www.").unwrap_or(&shown).to_owned()
}

/// FaviconFallback's first displayed host letter; local addresses and numeric hosts use a globe.
pub fn favicon_initial(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    if !matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "ftp"
    ) {
        return String::new();
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if host.is_empty()
        || host.starts_with('[')
        || host.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return String::new();
    }
    let shown = bay_core::input::idn::display_host(&host.to_lowercase());
    shown
        .strip_prefix("www.")
        .unwrap_or(&shown)
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// Whether every word of the search is in one of the fields, Punycode hosts also as shown (matchesQuery).
pub fn matches_query(query: &str, fields: &[&str]) -> bool {
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return true;
    }
    let hay = fields
        .iter()
        .map(|f| {
            if f.to_ascii_lowercase().contains("xn--") {
                format!("{f} {}", bay_core::input::url::url_for_display(f))
            } else {
                (*f).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// Each day's header followed by its pages that match `query` (listItems). `history` is newest first.
pub fn list_items(history: &[HistoryEntry], query: &str, now: f64) -> Vec<HistoryItem> {
    let matches: Vec<&HistoryEntry> = history
        .iter()
        .filter(|h| matches_query(query, &[&h.title, &h.url]))
        .collect();
    let mut out = Vec::new();
    let mut day = i64::MIN;
    for (i, entry) in matches.iter().enumerate() {
        let start = day_start(entry.last_visit.0);
        if start != day {
            day = start;
            out.push(HistoryItem::Day {
                start,
                label: day_label(start, now),
            });
        }
        let last = matches
            .get(i + 1)
            .is_none_or(|next| day_start(next.last_visit.0) != start);
        let first = matches!(out.last(), Some(HistoryItem::Day { .. }));
        out.push(HistoryItem::Page {
            url: entry.url.clone(),
            first,
            last,
        });
    }
    out
}

/// Clear Browsing Data's time ranges (ClearDataDialog RANGES): id, title, and how far back (None: all time).
pub const CLEAR_RANGES: [(&str, &str, Option<f64>); 5] = [
    ("hour", "Last hour", Some(3_600_000.)),
    ("day", "Last 24 hours", Some(86_400_000.)),
    ("week", "Last 7 days", Some(7. * 86_400_000.)),
    ("month", "Last 4 weeks", Some(28. * 86_400_000.)),
    ("all", "All time", None),
];

/// What clearing does (clearData): from when (None: all time), and the kinds of the engine's data that go; none for
/// a private space, whose data is the engine's own and goes with its window.
pub fn clear_plan(
    space_id: &str,
    range: &str,
    now: f64,
    history: bool,
    site_data: bool,
) -> (Option<f64>, Vec<&'static str>) {
    let since = CLEAR_RANGES
        .iter()
        .find(|(id, _, _)| *id == range)
        .and_then(|(_, _, back)| *back)
        .map(|back| now - back);
    let mut types = Vec::new();
    if history {
        types.push("history");
    }
    if site_data {
        types.extend(["siteData", "cache"]);
    }
    if bay_state::store::is_incognito_space(space_id) {
        types.clear();
    }
    (since, types)
}

/// What the dialog says when the engine couldn't clear its part: the app's history had gone by then.
pub fn clear_failed(history: bool, site_data: bool) -> &'static str {
    match (history, site_data) {
        (true, true) => {
            "Bay's history was cleared, but the engine couldn't clear all the selected browsing data. Try again."
        }
        (true, false) => {
            "Bay's history was cleared, but the engine's history couldn't be. Try again."
        }
        _ => "Cookies, site data and cached files couldn't be cleared. Try again.",
    }
}
