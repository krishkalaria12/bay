//! Meetings in the Mac's calendar (activity/meetings.ts, calendarService.ts): the calendar sites, a call's link and
//! provider, the meeting on now or next, the join and alert timing, the texts the preview, badge and alert show, and
//! the development calendar fixture.

use chrono::{Datelike, Local, TimeZone, Timelike};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

const MINUTE: f64 = 60_000.;

/// How far ahead the calendar is read (CALENDAR_HORIZON_MS).
pub const CALENDAR_HORIZON_MS: f64 = 36. * 3_600_000.;
/// How long before its start a meeting can be joined (JOINABLE_BEFORE_MS).
pub const JOINABLE_BEFORE_MS: f64 = 10. * MINUTE;
/// The calendar fixture's document in the data folder, read in place of the Mac's calendar.
pub const FIXTURE_DOC: &str = "calendar-fixture.json";

/// Someone invited, as the native side reports them (CalendarParticipant).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Participant {
    pub name: String,
    pub email: String,
    pub status: String,
    pub me: bool,
}

/// One occurrence of an event (SystemCalendarEvent); times in ms since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CalendarEvent {
    pub id: String,
    pub occurrence: String,
    pub calendar_id: String,
    pub color: String,
    pub title: String,
    pub start: f64,
    pub end: f64,
    pub all_day: bool,
    pub location: String,
    pub notes: String,
    pub url: String,
    pub cancelled: bool,
    pub declined: bool,
    pub organizer: Option<Participant>,
    pub attendees: Vec<Participant>,
}

/// A calendar the Mac holds (SystemCalendar).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SystemCalendar {
    pub id: String,
    pub title: String,
    pub color: String,
    pub account: String,
    pub account_type: String,
    pub owned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Meet,
    Zoom,
    Teams,
    Webex,
}

/// A call: who hosts it, and the key two links to one call share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub provider: Provider,
    pub key: String,
}

fn parts(url: &str) -> (String, String) {
    bay_core::input::url::parse_url(url)
        .filter(|p| !p.host.is_empty())
        .map(|p| {
            let path = if p.path.is_empty() {
                "/".to_owned()
            } else {
                p.path
            };
            (p.host, path)
        })
        .unwrap_or_default()
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|_| Regex::new("$^").expect("an empty pattern"))
}

static MEET: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)^/([a-z]{3,4}-[a-z]{3,4}-[a-z]{3,4})(?:[^A-Za-z0-9_]|$)"));
static ZOOM: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^/(?:j|s|w|wc(?:/join)?|my)/([A-Za-z0-9_.-]+)"));
static ZOOM_WC: LazyLock<Regex> = LazyLock::new(|| regex(r"^/wc/([0-9]+)/join"));
static WEBEX: LazyLock<Regex> = LazyLock::new(|| regex(r"^/(meet|join|[A-Za-z0-9_-]+/j\.php)"));
static OUTLOOK: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^outlook\.(live|office|office365)\.com$"));
static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r#"https?://[^\s<>"'`)\]]+"#));

fn teams_host(h: &str) -> bool {
    matches!(
        h,
        "teams.microsoft.com" | "teams.cloud.microsoft" | "teams.live.com"
    )
}

/// A calendar site (isCalendarUrl): Google, Notion, Proton, Fantastical, Outlook's and iCloud's calendars, Teams.
pub fn is_calendar_url(url: &str) -> bool {
    let (h, p) = parts(url);
    match h.as_str() {
        "calendar.google.com"
        | "calendar.notion.so"
        | "calendar.proton.me"
        | "app.fantastical.com" => true,
        "outlook.cloud.microsoft" => p.starts_with("/calendar"),
        "www.icloud.com" | "icloud.com" => p.starts_with("/calendar"),
        h if OUTLOOK.is_match(h) => p.starts_with("/calendar"),
        h if teams_host(h) => !is_meeting_url(url),
        _ => false,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The call a link joins (meetingOf), or None.
pub fn meeting_of(url: &str) -> Option<Call> {
    let (h, p) = parts(url);
    if h == "meet.google.com" {
        let code = MEET.captures(&p)?.get(1)?.as_str().to_lowercase();
        return Some(Call {
            provider: Provider::Meet,
            key: format!("meet:{code}"),
        });
    }
    if h == "zoom.us" || h.ends_with(".zoom.us") || h == "zoom.com" || h.ends_with(".zoom.com") {
        let id = ZOOM
            .captures(&p)
            .or_else(|| ZOOM_WC.captures(&p))?
            .get(1)?
            .as_str()
            .to_lowercase();
        return Some(Call {
            provider: Provider::Zoom,
            key: format!("zoom:{id}"),
        });
    }
    if teams_host(&h) {
        let joins = p.starts_with("/l/meetup-join/")
            || p.starts_with("/meet/")
            || (p.starts_with("/v2/") && url.contains("meetup-join"));
        return joins.then(|| Call {
            provider: Provider::Teams,
            key: format!(
                "teams:{}",
                percent_decode(&p).chars().take(160).collect::<String>()
            ),
        });
    }
    if h.ends_with(".webex.com") && WEBEX.is_match(&p) {
        return Some(Call {
            provider: Provider::Webex,
            key: format!("webex:{h}{p}"),
        });
    }
    None
}

pub fn is_meeting_url(url: &str) -> bool {
    meeting_of(url).is_some()
}

/// The hosts an invitation's links to skip as noise (NOISE): help pages, dial-ins, the call's own site.
fn noise(h: &str) -> bool {
    let under = |d: &str| h == d || h.ends_with(&format!(".{d}"));
    under("support.google.com")
        || under("accounts.google.com")
        || h.starts_with("tel.")
        || under("aka.ms")
        || under("go.microsoft.com")
        || under("microsoft.com")
        || under("zoom.us")
        || under("zoom.com")
        || under("apple.com")
        || h == "calendar.google.com"
        || h == "meet.google.com"
}

fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in LINK.find_iter(text) {
        let url = m.as_str().trim_end_matches(['.', ',', ';', ':']).to_owned();
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// The event's call link: the first link to a call in its URL, location or notes (joinLink).
pub fn join_link(event: &CalendarEvent) -> Option<(String, Provider)> {
    for text in [&event.url, &event.location, &event.notes] {
        for url in links(text) {
            if let Some(call) = meeting_of(&url) {
                return Some((url, call.provider));
            }
        }
    }
    None
}

/// The invitation's other links, for Open All and Join (relatedLinks).
pub fn related_links(event: &CalendarEvent) -> Vec<String> {
    let join = join_link(event).map(|(url, _)| url);
    links(&format!("{} {} {}", event.url, event.location, event.notes))
        .into_iter()
        .filter(|u| {
            if join.as_deref() == Some(u.as_str()) || is_meeting_url(u) {
                return false;
            }
            let (h, _) = parts(u);
            !h.is_empty() && !noise(&h)
        })
        .collect()
}

/// A meeting: timed, not cancelled and not declined (isMeeting).
pub fn is_meeting(e: &CalendarEvent) -> bool {
    !e.all_day && !e.cancelled && !e.declined
}

fn earliest<'a>(list: impl Iterator<Item = &'a CalendarEvent>) -> Option<&'a CalendarEvent> {
    list.fold(None, |best: Option<&CalendarEvent>, e| match best {
        Some(b) if b.start <= e.start => Some(b),
        _ => Some(e),
    })
}

fn latest<'a>(list: impl Iterator<Item = &'a CalendarEvent>) -> Option<&'a CalendarEvent> {
    list.fold(None, |best: Option<&CalendarEvent>, e| match best {
        Some(b) if b.start >= e.start => Some(b),
        _ => Some(e),
    })
}

/// The meeting on now (the one that started last), else the next one (currentOrNext).
pub fn current_or_next(events: &[CalendarEvent], now: f64) -> Option<&CalendarEvent> {
    let meetings = || events.iter().filter(|e| is_meeting(e) && e.end > now);
    latest(meetings().filter(|e| e.start <= now)).or_else(|| earliest(meetings()))
}

/// The meeting ⌃⌘J joins (joinableMeeting): one with a call link that's on now, or starts within `lead_ms`. The one
/// that started last wins, else the soonest.
pub fn joinable_meeting(
    events: &[CalendarEvent],
    now: f64,
    lead_ms: f64,
) -> Option<&CalendarEvent> {
    let open = || {
        events.iter().filter(|e| {
            is_meeting(e) && e.end > now && e.start - lead_ms <= now && join_link(e).is_some()
        })
    };
    latest(open().filter(|e| e.start <= now)).or_else(|| earliest(open()))
}

/// The event a call's tab is for: the meeting with the same call nearest now (eventForCall).
pub fn event_for_call<'a>(
    events: &'a [CalendarEvent],
    url: &str,
    now: f64,
) -> Option<&'a CalendarEvent> {
    let key = meeting_of(url)?.key;
    events
        .iter()
        .filter(|e| {
            is_meeting(e)
                && join_link(e)
                    .and_then(|(u, _)| meeting_of(&u))
                    .is_some_and(|c| c.key == key)
        })
        .fold(None, |best: Option<&CalendarEvent>, e| match best {
            Some(b) if (b.start - now).abs() <= (e.start - now).abs() => Some(b),
            _ => Some(e),
        })
}

/// The calendar favorite's badge (badgeText): "Now", or the minutes or hours to the next meeting within the hour.
pub fn badge_text(events: &[CalendarEvent], now: f64, within_ms: f64) -> Option<String> {
    let e = current_or_next(events, now)?;
    if e.start <= now {
        return Some("Now".into());
    }
    let ms = e.start - now;
    if ms > within_ms {
        return None;
    }
    let min = (ms / MINUTE).ceil() as i64;
    Some(if min >= 60 {
        format!("{}h", min / 60)
    } else {
        format!("{min}m")
    })
}

/// "Now", "in 5 min", "1 hr 30 min ago" (relativeTime).
pub fn relative_time(at: f64, now: f64) -> String {
    let min = js_round((at - now) / MINUTE);
    if min == 0 {
        return "Now".into();
    }
    let abs = min.abs();
    let text = if abs >= 60 {
        if abs % 60 != 0 {
            format!("{} hr {} min", abs / 60, abs % 60)
        } else {
            format!("{} hr", abs / 60)
        }
    } else {
        format!("{abs} min")
    };
    if min > 0 {
        format!("in {text}")
    } else {
        format!("{text} ago")
    }
}

/// Math.round: halves go up.
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// "just now", "5 min ago", "2 hr ago", "yesterday", "3 days ago" (ago).
pub fn ago(at: f64, now: f64) -> String {
    let min = ((now - at).max(0.) / MINUTE).floor() as i64;
    if min < 1 {
        return "just now".into();
    }
    if min < 60 {
        return format!("{min} min ago");
    }
    let hr = min / 60;
    if hr < 24 {
        return format!("{hr} hr ago");
    }
    let days = hr / 24;
    if days == 1 {
        "yesterday".into()
    } else {
        format!("{days} days ago")
    }
}

/// "12 min left", "1 hr 5 min left", "Ending now" (timeRemaining).
pub fn time_remaining(end: f64, now: f64) -> String {
    let min = ((end - now) / MINUTE).ceil() as i64;
    if min <= 0 {
        return "Ending now".into();
    }
    if min >= 60 {
        format!("{} hr {} min left", min / 60, min % 60)
    } else {
        format!("{min} min left")
    }
}

/// A participant's name, else their address's name (displayName).
pub fn display_name(p: &Participant) -> String {
    if !p.name.is_empty() {
        return p.name.clone();
    }
    match p.email.split('@').next() {
        Some(local) if !local.is_empty() => local.to_owned(),
        _ => "Guest".into(),
    }
}

/// The others invited: "Mira", "Mira and Sam", "Mira, Sam and 2 more" (attendeesLabel).
pub fn attendees_label(event: &CalendarEvent) -> String {
    let names: Vec<String> = event
        .attendees
        .iter()
        .filter(|p| !p.me)
        .map(display_name)
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

/// "1 guest", "4 guests" (guestsLabel).
pub fn guests_label(event: &CalendarEvent) -> String {
    match event.attendees.len() {
        1 => "1 guest".into(),
        n => format!("{n} guests"),
    }
}

fn local(ms: f64) -> chrono::DateTime<Local> {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .unwrap_or_else(Local::now)
}

/// "9:05 AM" in the Mac's time zone.
pub fn clock(ms: f64) -> String {
    let d = local(ms);
    let h = d.hour();
    format!(
        "{}:{:02} {}",
        if h.is_multiple_of(12) { 12 } else { h % 12 },
        d.minute(),
        if h < 12 { "AM" } else { "PM" }
    )
}

/// "9:00 AM – 9:30 AM" (timeRange).
pub fn time_range(event: &CalendarEvent) -> String {
    format!("{} \u{2013} {}", clock(event.start), clock(event.end))
}

/// "Mon, Nov 30": the preview's date (toLocaleDateString with a short weekday, month and day).
pub fn short_date(ms: f64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let d = local(ms);
    format!(
        "{}, {} {}",
        DAYS[d.weekday().num_days_from_sunday() as usize],
        MONTHS[d.month0() as usize],
        d.day()
    )
}

/// The local midnight the moment's day starts at, and the last millisecond of that day.
pub fn day_bounds(ms: f64) -> (f64, f64) {
    let d = local(ms);
    let at = |h, m, s| {
        Local
            .with_ymd_and_hms(d.year(), d.month(), d.day(), h, m, s)
            .earliest()
            .map(|t| t.timestamp_millis() as f64)
    };
    let start = at(0, 0, 0).unwrap_or(ms);
    let end = at(23, 59, 59).map_or(ms, |t| t + 999.);
    (start, end)
}

/// The join button's tooltip and the alert's button (joinTitle).
pub fn join_title(provider: Option<Provider>) -> &'static str {
    match provider {
        Some(Provider::Meet) => "Join with Google Meet",
        Some(Provider::Zoom) => "Join with Zoom",
        Some(Provider::Teams) => "Join Microsoft Teams Meeting",
        _ => "Join",
    }
}

/// The minutes before a meeting its alert comes (ALERT_LEADS' minutes): None for Never or an unknown lead.
pub fn alert_lead_minutes(lead: &str) -> Option<f64> {
    match lead {
        "start" => Some(0.),
        "1" | "2" | "3" | "5" | "10" => lead.parse().ok(),
        _ => None,
    }
}

/// The meetings whose alert is due (dueAlerts): from `lead_minutes` before the start until five minutes in (or its
/// end), not dismissed, soonest first.
pub fn due_alerts<'a>(
    events: &'a [CalendarEvent],
    now: f64,
    lead_minutes: f64,
    dismissed: &[String],
) -> Vec<&'a CalendarEvent> {
    let mut due: Vec<&CalendarEvent> = events
        .iter()
        .filter(|e| {
            is_meeting(e)
                && !dismissed.contains(&e.occurrence)
                && now >= e.start - lead_minutes * MINUTE
                && now < e.end.min(e.start + 5. * MINUTE)
        })
        .collect();
    due.sort_by(|a, b| a.start.total_cmp(&b.start));
    due
}

/// What the calendar preview lists (CalendarPreview): today's events not cancelled or declined, and of them those
/// still to end, all-day ones first.
pub struct Agenda<'a> {
    pub today: usize,
    pub all_day: Vec<&'a CalendarEvent>,
    pub timed: Vec<&'a CalendarEvent>,
}

pub fn agenda(events: &[CalendarEvent], now: f64) -> Agenda<'_> {
    let (start, end) = day_bounds(now);
    let today: Vec<&CalendarEvent> = events
        .iter()
        .filter(|e| !e.cancelled && !e.declined && e.start <= end && e.end > start)
        .collect();
    let upcoming = today.iter().filter(|e| e.end > now);
    Agenda {
        today: today.len(),
        all_day: upcoming.clone().filter(|e| e.all_day).copied().collect(),
        timed: upcoming.filter(|e| !e.all_day).copied().collect(),
    }
}

/// The preview's Join: a meeting with a call link, from ten minutes before its start until its end.
pub fn joinable_now(event: &CalendarEvent, now: f64) -> bool {
    join_link(event).is_some()
        && is_meeting(event)
        && now >= event.start - JOINABLE_BEFORE_MS
        && now < event.end
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FixtureEvent {
    #[serde(flatten)]
    event: CalendarEvent,
    start_in_minutes: f64,
    duration_minutes: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Fixture {
    calendars: Vec<SystemCalendar>,
    events: Vec<FixtureEvent>,
}

/// The development fixture (loadFixture): its calendars, and its events placed from `launched_at`'s minute.
pub fn fixture(text: Option<&str>, launched_at: f64) -> (Vec<SystemCalendar>, Vec<CalendarEvent>) {
    let raw: Fixture = text
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    let base = (launched_at / MINUTE).floor() * MINUTE;
    let events = raw
        .events
        .into_iter()
        .map(|f| {
            let start = base + f.start_in_minutes * MINUTE;
            CalendarEvent {
                start,
                end: start + f.duration_minutes * MINUTE,
                occurrence: format!("{}@{}", f.event.id, start as i64),
                ..f.event
            }
        })
        .collect();
    (raw.calendars, events)
}

/// The calendars shown: those not hidden (visibleCalendars).
pub fn visible_calendars(calendars: &[SystemCalendar], hidden: &[String]) -> Vec<String> {
    calendars
        .iter()
        .filter(|c| !hidden.contains(&c.id))
        .map(|c| c.id.clone())
        .collect()
}

/// An avatar's initials (Avatar): the first letters of the name's first two words.
pub fn initials(name: &str) -> String {
    let text: String = name
        .split([' ', '\t', '\n', '.', '_', '-'])
        .filter(|p| !p.is_empty())
        .take(2)
        .filter_map(|p| p.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if text.is_empty() { "?".into() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_792_922_400_000.;

    fn event(id: &str, start_min: f64, end_min: f64) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            occurrence: id.into(),
            calendar_id: "c".into(),
            color: "#000".into(),
            title: id.into(),
            start: NOW + start_min * MINUTE,
            end: NOW + end_min * MINUTE,
            url: "https://meet.google.com/abc-defg-hij".into(),
            ..Default::default()
        }
    }

    fn id(e: Option<&CalendarEvent>) -> Option<&str> {
        e.map(|e| e.id.as_str())
    }

    #[test]
    fn joins_the_meeting_thats_on_or_about_to_start() {
        let lead = JOINABLE_BEFORE_MS;
        assert_eq!(
            id(joinable_meeting(&[event("soon", 2., 30.)], NOW, lead)),
            Some("soon")
        );
        assert_eq!(
            id(joinable_meeting(&[event("on", -5., 25.)], NOW, lead)),
            Some("on")
        );
        assert_eq!(
            id(joinable_meeting(&[event("later", 45., 60.)], NOW, lead)),
            None
        );
        assert_eq!(
            id(joinable_meeting(&[event("over", -60., -1.)], NOW, lead)),
            None
        );
        let room = CalendarEvent {
            url: String::new(),
            location: "Room 4".into(),
            ..event("room", -5., 25.)
        };
        assert_eq!(id(joinable_meeting(&[room], NOW, lead)), None);
    }

    #[test]
    fn declined_cancelled_and_all_day_events_arent_joined() {
        let lead = JOINABLE_BEFORE_MS;
        let declined = CalendarEvent {
            declined: true,
            ..event("declined", -1., 30.)
        };
        let cancelled = CalendarEvent {
            cancelled: true,
            ..event("cancelled", -1., 30.)
        };
        let day = CalendarEvent {
            all_day: true,
            ..event("day", -600., 600.)
        };
        for e in [declined, cancelled, day] {
            assert_eq!(id(joinable_meeting(&[e], NOW, lead)), None);
        }
    }

    #[test]
    fn of_several_the_one_that_started_last_wins_else_the_soonest() {
        let lead = JOINABLE_BEFORE_MS;
        let events = [
            event("early", -30., 30.),
            event("late", -5., 30.),
            event("next", 5., 30.),
        ];
        assert_eq!(id(joinable_meeting(&events, NOW, lead)), Some("late"));
        let events = [event("b", 8., 30.), event("a", 3., 30.)];
        assert_eq!(id(joinable_meeting(&events, NOW, lead)), Some("a"));
    }

    #[test]
    fn knows_calendar_sites_and_calls() {
        assert!(is_calendar_url(
            "https://calendar.google.com/calendar/u/0/r"
        ));
        assert!(is_calendar_url(
            "https://outlook.office.com/calendar/view/week"
        ));
        assert!(!is_calendar_url("https://outlook.office.com/mail/"));
        assert!(is_calendar_url("https://www.icloud.com/calendar/"));
        assert!(is_calendar_url("https://teams.microsoft.com/v2/"));
        assert!(!is_calendar_url(
            "https://teams.microsoft.com/l/meetup-join/19%3a1/0"
        ));
        assert!(!is_calendar_url("https://example.com/calendar"));
        assert_eq!(
            meeting_of("https://meet.google.com/ABC-defg-hij?authuser=0").map(|c| c.key),
            Some("meet:abc-defg-hij".into())
        );
        assert_eq!(meeting_of("https://meet.google.com/landing"), None);
        assert_eq!(
            meeting_of("https://acme.zoom.us/j/123456?pwd=x").map(|c| c.key),
            Some("zoom:123456".into())
        );
        assert_eq!(
            meeting_of("https://teams.microsoft.com/l/meetup-join/19%3ameeting/0").map(|c| c.key),
            Some("teams:/l/meetup-join/19:meeting/0".into())
        );
        assert_eq!(
            meeting_of("https://acme.webex.com/meet/mira").map(|c| c.provider),
            Some(Provider::Webex)
        );
        assert_eq!(meeting_of("not a url"), None);
    }

    #[test]
    fn finds_the_join_link_and_the_invitations_other_links() {
        let e = CalendarEvent {
            location: "https://meet.google.com/abc-defg-hij".into(),
            notes: "Spec: https://docs.google.com/document/d/x/edit.\nJoin: https://meet.google.com/abc-defg-hij\nhttps://support.google.com/a/users/answer/1, https://www.figma.com/file/y".into(),
            ..Default::default()
        };
        assert_eq!(
            join_link(&e),
            Some((
                "https://meet.google.com/abc-defg-hij".into(),
                Provider::Meet
            ))
        );
        assert_eq!(
            related_links(&e),
            [
                "https://docs.google.com/document/d/x/edit",
                "https://www.figma.com/file/y"
            ]
        );
        assert_eq!(join_link(&CalendarEvent::default()), None);
    }

    #[test]
    fn matches_a_call_to_its_nearest_event() {
        let events = [event("a", -120., -60.), event("b", 30., 60.)];
        assert_eq!(
            id(event_for_call(
                &events,
                "https://meet.google.com/abc-defg-hij",
                NOW
            )),
            Some("b")
        );
        assert_eq!(
            id(event_for_call(&events, "https://example.com", NOW)),
            None
        );
    }

    #[test]
    fn badges_the_meeting_on_now_or_within_the_hour() {
        assert_eq!(
            badge_text(&[event("on", -5., 20.)], NOW, 60. * MINUTE).as_deref(),
            Some("Now")
        );
        assert_eq!(
            badge_text(&[event("soon", 4.5, 20.)], NOW, 60. * MINUTE).as_deref(),
            Some("5m")
        );
        assert_eq!(
            badge_text(&[event("hour", 60., 90.)], NOW, 60. * MINUTE).as_deref(),
            Some("1h")
        );
        assert_eq!(
            badge_text(&[event("later", 61., 90.)], NOW, 60. * MINUTE),
            None
        );
        assert_eq!(badge_text(&[], NOW, 60. * MINUTE), None);
    }

    #[test]
    fn says_how_long_until_and_since() {
        assert_eq!(relative_time(NOW, NOW), "Now");
        assert_eq!(relative_time(NOW + 5. * MINUTE, NOW), "in 5 min");
        assert_eq!(relative_time(NOW - 90. * MINUTE, NOW), "1 hr 30 min ago");
        assert_eq!(relative_time(NOW + 120. * MINUTE, NOW), "in 2 hr");
        assert_eq!(ago(NOW - 30_000., NOW), "just now");
        assert_eq!(ago(NOW - 5. * MINUTE, NOW), "5 min ago");
        assert_eq!(ago(NOW - 26. * 60. * MINUTE, NOW), "yesterday");
        assert_eq!(ago(NOW - 72. * 60. * MINUTE, NOW), "3 days ago");
        assert_eq!(time_remaining(NOW + 12. * MINUTE, NOW), "12 min left");
        assert_eq!(time_remaining(NOW + 65. * MINUTE, NOW), "1 hr 5 min left");
        assert_eq!(time_remaining(NOW, NOW), "Ending now");
    }

    #[test]
    fn names_the_others_invited() {
        let p = |name: &str, email: &str, me: bool| Participant {
            name: name.into(),
            email: email.into(),
            me,
            ..Default::default()
        };
        let mut e = CalendarEvent::default();
        assert_eq!(attendees_label(&e), "");
        e.attendees = vec![p("", "me@acme.com", true), p("Mira", "", false)];
        assert_eq!(attendees_label(&e), "Mira");
        e.attendees.push(p("", "sam@acme.com", false));
        assert_eq!(attendees_label(&e), "Mira and sam");
        e.attendees.push(p("Ana", "", false));
        e.attendees.push(p("", "", false));
        assert_eq!(attendees_label(&e), "Mira, sam and 2 more");
        assert_eq!(guests_label(&e), "5 guests");
        assert_eq!(initials("Mira Chen"), "MC");
        assert_eq!(initials("ana@acme.com"), "AC");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn alerts_from_the_lead_until_five_minutes_in() {
        let lead = alert_lead_minutes("1").unwrap();
        let events = [
            event("b", 0.5, 30.),
            event("a", -4., 30.),
            event("c", -6., 30.),
        ];
        let due: Vec<&str> = due_alerts(&events, NOW, lead, &[])
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(due, ["a", "b"]);
        let due = due_alerts(&events, NOW, lead, &["a".into()]);
        assert_eq!(due.len(), 1);
        assert_eq!(alert_lead_minutes("never"), None);
        assert_eq!(alert_lead_minutes("start"), Some(0.));
        assert_eq!(join_title(Some(Provider::Zoom)), "Join with Zoom");
        assert_eq!(join_title(None), "Join");
    }

    #[test]
    fn places_the_fixtures_events_from_the_launch() {
        let text = r##"{"calendars": [{"id": "work", "title": "Work", "color": "#1A73E8"}],
            "events": [{"id": "standup", "calendarId": "work", "title": "Standup", "startInMinutes": -50,
                        "durationMinutes": 15, "attendees": [], "organizer": null}]}"##;
        let (calendars, events) = fixture(Some(text), NOW + 30_000.);
        assert_eq!(calendars[0].title, "Work");
        assert_eq!(events[0].start, NOW - 50. * MINUTE);
        assert_eq!(events[0].end, NOW - 35. * MINUTE);
        assert_eq!(
            events[0].occurrence,
            format!("standup@{}", (NOW - 50. * MINUTE) as i64)
        );
        assert_eq!(
            visible_calendars(&calendars, &["work".into()]),
            Vec::<String>::new()
        );
        assert!(fixture(None, NOW).1.is_empty());
    }

    #[test]
    fn lists_todays_agenda() {
        let (start, end) = day_bounds(NOW);
        assert!(start <= NOW && NOW <= end);
        let mut over = event("over", -60., -30.);
        over.start = start.max(NOW - 60. * MINUTE);
        let mut day = event("day", 0., 0.);
        (day.start, day.end, day.all_day) = (start, end + 1., true);
        let next = event("next", 1., 2.);
        let declined = CalendarEvent {
            declined: true,
            ..event("declined", 1., 2.)
        };
        let events = [over, day, next, declined];
        let a = agenda(&events, NOW);
        assert_eq!(a.all_day.len(), 1);
        assert_eq!(
            a.timed.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["next"]
        );
        assert!(joinable_now(a.timed[0], NOW));
        assert!(short_date(NOW).len() >= 10);
    }
}
