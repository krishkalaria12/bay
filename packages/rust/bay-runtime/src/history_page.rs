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
    let today = day_start(now);
    let yesterday = day_start(today as f64 - 1.);
    day_label_with(start, today, yesterday)
}

fn day_label_with(start: i64, today: i64, yesterday: i64) -> String {
    let d = local(start as f64);
    let full = format!(
        "{}, {} {}, {}",
        DAYS[d.weekday().num_days_from_sunday() as usize],
        MONTHS[d.month0() as usize],
        d.day(),
        d.year()
    );
    if start == today {
        format!("Today \u{2013} {full}")
    } else if start == yesterday {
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

fn contains_ascii_icase(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let first = n[0];
    let first_upper = first.to_ascii_uppercase();
    let last_start = h.len() - n.len();
    let mut i = 0;
    while i <= last_start {
        let b = h[i];
        if (b == first || b == first_upper) && h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return true;
        }
        i += 1;
    }
    false
}

/// Precompiled query for filtering many history or bookmark rows without re-splitting or allocating per row.
pub struct CompiledQuery {
    words: Vec<String>,
    all_ascii: bool,
}

impl CompiledQuery {
    pub fn new(query: &str) -> Self {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let all_ascii = words.iter().all(|w| w.is_ascii());
        Self { words, all_ascii }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.words.is_empty() {
            return true;
        }
        if self.all_ascii {
            // Fast path: check ASCII case-insensitive substring across fields with zero allocations.
            let matched = self
                .words
                .iter()
                .all(|w| fields.iter().any(|f| contains_ascii_icase(f, w)));
            if matched {
                return true;
            }
            // Only pay for a punycode scan if the fast ASCII match missed.
            if !fields.iter().any(|f| contains_ascii_icase(f, "xn--")) {
                return false;
            }
        }
        // Fallback for non-ASCII or punycode display URLs.
        let mut hay = String::new();
        for (idx, f) in fields.iter().enumerate() {
            if idx > 0 {
                hay.push(' ');
            }
            hay.push_str(&f.to_lowercase());
            if contains_ascii_icase(f, "xn--") {
                hay.push(' ');
                hay.push_str(&bay_core::input::url::url_for_display(f).to_lowercase());
            }
        }
        self.words.iter().all(|w| hay.contains(w.as_str()))
    }
}

/// Whether every word of the search is in one of the fields, Punycode hosts also as shown (matchesQuery).
pub fn matches_query(query: &str, fields: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    let has_whitespace = query.bytes().any(|b| b.is_ascii_whitespace())
        || (!query.is_ascii() && query.chars().any(char::is_whitespace));
    if query.is_ascii() && !has_whitespace {
        let mut buf = [0u8; 64];
        if query.len() <= buf.len() {
            for (dst, &src) in buf.iter_mut().zip(query.as_bytes()) {
                *dst = src.to_ascii_lowercase();
            }
            let needle = std::str::from_utf8(&buf[..query.len()]).unwrap_or_default();
            let mut has_punycode = false;
            for f in fields {
                if contains_ascii_icase(f, needle) {
                    return true;
                }
                if contains_ascii_icase(f, "xn--") {
                    has_punycode = true;
                }
            }
            if !has_punycode {
                return false;
            }
        }
    }
    CompiledQuery::new(query).matches(fields)
}

/// Each day's header followed by its pages that match `query` (listItems). `history` is newest first.
pub fn list_items(history: &[HistoryEntry], query: &str, now: f64) -> Vec<HistoryItem> {
    let compiled = CompiledQuery::new(query);
    let mut out = Vec::with_capacity(if compiled.is_empty() {
        history.len() + 32
    } else {
        64
    });
    let today = day_start(now);
    let yesterday = day_start((today - 1) as f64);
    let mut section_day = i64::MIN;
    let mut current_day = i64::MIN;
    let mut current_day_end = i64::MIN;
    let mut last_page_idx: Option<usize> = None;
    for entry in history {
        if !compiled.is_empty() && !compiled.matches(&[&entry.title, &entry.url]) {
            continue;
        }
        let ms = entry.last_visit.0;
        let ms_i = ms as i64;
        let start = if ms_i >= current_day && ms_i < current_day_end {
            current_day
        } else {
            let s = day_start(ms);
            current_day = s;
            current_day_end = Local
                .timestamp_millis_opt(s)
                .single()
                .and_then(|d| {
                    d.date_naive()
                        .succ_opt()
                        .and_then(|next| next.and_hms_opt(0, 0, 0))
                        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
                })
                .map_or(s.saturating_add(86_400_000), |d| d.timestamp_millis());
            s
        };
        let mut first = false;
        if start != section_day {
            if let Some(prev_idx) = last_page_idx
                && let Some(HistoryItem::Page { last, .. }) = out.get_mut(prev_idx)
            {
                *last = true;
            }
            section_day = start;
            out.push(HistoryItem::Day {
                start,
                label: day_label_with(start, today, yesterday),
            });
            first = true;
        }
        last_page_idx = Some(out.len());
        out.push(HistoryItem::Page {
            url: entry.url.clone(),
            first,
            last: false,
        });
    }
    if let Some(prev_idx) = last_page_idx
        && let Some(HistoryItem::Page { last, .. }) = out.get_mut(prev_idx)
    {
        *last = true;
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
