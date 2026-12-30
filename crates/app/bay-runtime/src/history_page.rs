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
        /// Its place in the history the list was made from.
        entry: usize,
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

/// What a list was made from (`list_items`): while it's the same, so is the list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListKey {
    revision: u64,
    query: String,
    today: i64,
    // Two zones can agree on today's offset but group older visits differently.
    zone: Option<String>,
    style: DateStyle,
}

impl ListKey {
    /// `revision` is the history's (`Browser::history_revision`).
    pub fn new(revision: u64, query: &str, now: f64, style: DateStyle) -> Self {
        // Looking up the system zone can invalidate OS caches. Check at most once
        // a second, like chrono's local time zone, even while scrolling.
        thread_local! {
            static ZONE: std::cell::RefCell<(f64, Option<String>)> =
                const { std::cell::RefCell::new((f64::NEG_INFINITY, None)) };
        }
        let zone = ZONE.with_borrow_mut(|(checked, name)| {
            if (now - *checked).abs() >= 1_000. {
                *checked = now;
                *name = iana_time_zone::get_timezone().ok();
            }
            name.clone()
        });
        Self {
            revision,
            query: query.to_owned(),
            today: day_start(now),
            zone,
            style,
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
    let midnight = d.date_naive().and_time(chrono::NaiveTime::MIN);
    let first = |second| {
        Local
            .from_local_datetime(&(midnight + chrono::Duration::seconds(second)))
            .earliest()
    };
    if let Some(start) = first(0) {
        return start.timestamp_millis();
    }
    // Some zones advance the clock at midnight. Find the first representable second.
    let (mut low, mut high) = (0, i64::from(d.num_seconds_from_midnight()));
    while low < high {
        let mid = (low + high) / 2;
        if first(mid).is_some() {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    first(low).map_or(ms as i64, |m| m.timestamp_millis())
}

/// How the system writes dates and times: which comes first, the day or the month, and whether hours go to 24. Every
/// date and time a list shows is written with it, so none disagree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DateStyle {
    pub day_first: bool,
    pub hours_24: bool,
}

impl DateStyle {
    /// Read from how the system writes one moment, as a date alone (`false`) or with its time (`true`). The month
    /// first and hours to 12 where it has no answer.
    pub fn of(write: impl Fn(f64, bool) -> Option<String>) -> Self {
        let sample = Local
            .with_ymd_and_hms(2001, 11, 22, 15, 4, 5)
            .earliest()
            .map_or(0., |d| d.timestamp_millis() as f64);
        let date = write(sample, false).unwrap_or_default();
        Self {
            day_first: date
                .find("22")
                .zip(date.find("11"))
                .is_some_and(|(day, month)| day < month),
            hours_24: write(sample, true).is_some_and(|text| text.contains("15")),
        }
    }

    /// "December 22" or "22 December".
    fn day(self, d: &chrono::DateTime<Local>, month: &str) -> String {
        if self.day_first {
            format!("{} {month}", d.day())
        } else {
            format!("{month} {}", d.day())
        }
    }

    fn with_year(self, day: &str, year: i32) -> String {
        format!("{day}{} {year}", if self.day_first { "" } else { "," })
    }
}

/// "Today – Sunday, November 29", with the year only on a day from another one.
fn day_label_with(start: i64, today: i64, yesterday: i64, style: DateStyle) -> String {
    let d = local(start as f64);
    let mut full = format!(
        "{}, {}",
        DAYS[d.weekday().num_days_from_sunday() as usize],
        style.day(&d, MONTHS[d.month0() as usize]),
    );
    if d.year() != local(today as f64).year() {
        full = style.with_year(&full, d.year());
    }
    if start == today {
        format!("Today \u{2013} {full}")
    } else if start == yesterday {
        format!("Yesterday \u{2013} {full}")
    } else {
        full
    }
}

/// "9:05 PM", or "21:05".
pub fn time_label(ms: f64, style: DateStyle) -> String {
    let d = local(ms);
    if style.hours_24 {
        return format!("{:02}:{:02}", d.hour(), d.minute());
    }
    let (pm, hour) = d.hour12();
    format!("{hour}:{:02} {}", d.minute(), if pm { "PM" } else { "AM" })
}

/// When something happened, as a list says it: "Today, 10:50 AM", "Yesterday, 4:12 PM", then its date alone.
pub fn moment_label(at: f64, now: f64, style: DateStyle) -> String {
    match recent_day(at, now) {
        Some(day) => format!("{day}, {}", time_label(at, style)),
        None => short_date(at, now, style),
    }
}

/// When something was last changed: "Edited today", "Edited yesterday", then "Edited Tue, Dec 22".
pub fn edited_label(at: f64, now: f64, style: DateStyle) -> String {
    let when = recent_day(at, now).map_or_else(|| short_date(at, now, style), str::to_lowercase);
    format!("Edited {when}")
}

fn recent_day(at: f64, now: f64) -> Option<&'static str> {
    let (day, today) = (day_start(at), day_start(now));
    if day == today {
        Some("Today")
    } else if day == day_start((today - 1) as f64) {
        Some("Yesterday")
    } else {
        None
    }
}

/// "Tue, Dec 22" this year, "Dec 22, 2025" in another.
fn short_date(at: f64, now: f64, style: DateStyle) -> String {
    let d = local(at);
    let day = style.day(&d, &MONTHS[d.month0() as usize][..3]);
    if d.year() == local(now).year() {
        let weekday = DAYS[d.weekday().num_days_from_sunday() as usize];
        format!("{}, {day}", &weekday[..3])
    } else {
        style.with_year(&day, d.year())
    }
}

/// The site a row names: the app page's own name, else the host as shown, without www (hostLabel).
pub fn host_label(url: &str) -> String {
    if let Some(app) = bay_core::input::app_urls::app_url_origin(url) {
        return app;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_owned();
    };
    let Some(host) = parsed.host_str() else {
        return url.to_owned();
    };
    let shown = bay_core::input::idn::display_host(&host.to_ascii_lowercase());
    shown.strip_prefix("www.").unwrap_or(&shown).to_owned()
}

/// The site to write after a page's title: none where the title is its address already, or it's one of Bay's own
/// pages, which go by their names alone.
pub fn site_beside(title: &str, url: &str) -> Option<String> {
    let site = host_label(url);
    let named = title.strip_prefix("www.").unwrap_or(title);
    let said = title == url || named.eq_ignore_ascii_case(&site);
    (!site.is_empty() && !said && crate::site::address::own_page(url).is_none()).then_some(site)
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
pub fn list_items(
    history: &[HistoryEntry],
    query: &str,
    now: f64,
    style: DateStyle,
) -> Vec<HistoryItem> {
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
    for (at, entry) in history.iter().enumerate() {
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
                label: day_label_with(start, today, yesterday, style),
            });
            first = true;
        }
        last_page_idx = Some(out.len());
        out.push(HistoryItem::Page {
            url: entry.url.clone(),
            entry: at,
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

/// What the dialog says when the engine couldn't clear these kinds: the app's own history, if picked, had gone by then.
pub fn clear_failed(history: bool, failed: &[String]) -> String {
    let kinds: Vec<&str> = failed
        .iter()
        .map(|kind| match kind.as_str() {
            "history" => "the engine\u{2019}s history",
            "siteData" => "cookies and site data",
            _ => "cached files",
        })
        .collect();
    let kinds = kinds.join(", ");
    if history {
        format!(
            "Bay\u{2019}s history was cleared, but not everything else. Still there: {kinds}. Try again."
        )
    } else {
        format!("Not everything could be cleared. Still there: {kinds}. Try again.")
    }
}
