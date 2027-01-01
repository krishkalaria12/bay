//! The Mac's calendar in the app (activity/calendar.ts, calendarService.ts, meetingGroups.ts, meetingAlerts.ts): its
//! events, read at launch, when the calendar changes and every five minutes, only once access was given (the app
//! never asks here: Settings and the preview's link do); the call groups the store's changes and a half-hourly sweep
//! keep; and the meeting alert that comes as a meeting is about to start. With `BAY_CALENDAR_FIXTURE=1` the data
//! folder's calendar-fixture.json stands in for the Mac's calendar.

pub mod alert;
pub mod preview;

use std::cell::RefCell;
use std::time::SystemTime;

use bay_host::{AppHost, HostExt};
use bay_platform::calendar::{self as system_calendar, CalendarAccess};
use bay_platform::data_dir;
use bay_platform::services::Verb;
use bay_runtime::live_doc::{self, CalendarSettings, MeetingGroups};
use bay_runtime::meeting_groups::{self, Seen};
use bay_runtime::meetings::{self, CalendarEvent, SystemCalendar};
use bay_state::SaveError;
use bay_state::model::Tab;
use bay_state::store::{Browser, CreateWindow};
use gpui::{App, Context};

/// The calendar needs the sidebar's row position to anchor alerts and can close a hover card.
pub trait CalendarWindow: Sized + 'static {
    fn window_id(&self) -> &str;
    fn row_top(&self, key: &str, cx: &Context<Self>) -> Option<f32>;
    fn dismiss_hover(&mut self, cx: &mut Context<Self>);
}

/// How often the calendar is read again while nothing says it changed.
const REFRESH_EVERY_MS: f64 = 5. * 60_000.;
/// How often access, the calendar's changes, the hidden calendars and the alert are looked at.
const CHECK_EVERY_MS: f64 = 10_000.;

/// What the app may read of the calendar (CalendarAuthorization, or the fixture).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    NotAsked,
    Full,
    WriteOnly,
    Denied,
    Restricted,
    Fixture,
}

impl Access {
    /// The app may read the calendar (calendarConnected).
    fn connected(self) -> bool {
        matches!(self, Access::Full | Access::Fixture)
    }

    fn denied(self) -> bool {
        matches!(self, Access::Denied | Access::Restricted)
    }
}

/// What the app shows of the calendar (CalendarData), and when it next looks again.
#[derive(Default)]
pub struct Calendar {
    pub access: Access,
    pub calendars: Vec<SystemCalendar>,
    pub events: Vec<CalendarEvent>,
    pub loading: bool,
    /// Coalesce refreshes during a slow read without overlapping EventKit calls.
    read_again: bool,
    /// The meeting whose alert shows (useMeetingAlert).
    pub alert: Option<CalendarEvent>,
    hidden: Vec<String>,
    launched_at: f64,
    next_refresh: f64,
    next_check: f64,
    next_sweep: f64,
    minute: i64,
    /// The meeting Join Meeting would join, as the menu last named it.
    joinable: Option<String>,
    seen: Option<Seen>,
}

thread_local! {
    static CALENDAR: RefCell<Calendar> = RefCell::new(Calendar::default());
    /// live.json as last read, by its modification time and length, and its calendar settings once parsed.
    static LIVE: RefCell<Option<(SystemTime, u64, Option<String>)>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<((SystemTime, u64), CalendarSettings)>> = const { RefCell::new(None) };
}

/// Reads the calendar's state.
pub fn with<R>(read: impl FnOnce(&Calendar) -> R) -> R {
    CALENDAR.with_borrow(read)
}

fn fixture_mode() -> bool {
    std::env::var("BAY_CALENDAR_FIXTURE").as_deref() == Ok("1")
}

/// live.json's modification time and length: what says it changed.
fn live_key() -> Option<(SystemTime, u64)> {
    let path = data_dir()?.path(live_doc::LIVE_DOC).ok()?;
    let meta = std::fs::metadata(&path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// live.json's text, read again only when the file changed.
pub fn live_text() -> Option<String> {
    let dir = data_dir()?;
    let key = live_key()?;
    if let Some(text) = LIVE.with_borrow(|l| {
        l.as_ref()
            .filter(|(at, len, _)| (*at, *len) == key)
            .map(|(_, _, text)| text.clone())
    }) {
        return text;
    }
    let text = dir.read(live_doc::LIVE_DOC).ok().flatten();
    LIVE.with_borrow_mut(|l| *l = Some((key.0, key.1, text.clone())));
    text
}

/// Changes live.json; its text then, or `None` without a data folder.
fn change_live(edit: impl FnOnce(Option<&str>) -> String) -> Result<Option<String>, SaveError> {
    data_dir()
        .map(|dir| dir.change_object(live_doc::LIVE_DOC, edit))
        .transpose()
}

/// A change to live.json the person made: one that isn't saved is told.
fn change_live_for_person(
    cx: &mut App,
    edit: impl FnOnce(Option<&str>) -> String,
) -> Option<String> {
    change_live(edit).unwrap_or_else(|error| {
        bay_host::not_saved(
            live_doc::LIVE_DOC,
            "Couldn’t save your calendar settings",
            &error,
            cx,
        );
        None
    })
}

/// CalendarPreview's date in the Mac's locale, as toLocaleDateString formats it.
fn short_date(now: f64) -> String {
    bay_platform::services::ask(Verb::CalendarShortDate, &serde_json::json!({"now": now}))
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| meetings::short_date(now))
}

/// The calendar's settings (alerts, preview, badge, hidden calendars).
fn settings() -> CalendarSettings {
    with_settings(CalendarSettings::clone)
}

/// Reads the calendar's settings, parsed again only when live.json changed.
fn with_settings<R>(read: impl FnOnce(&CalendarSettings) -> R) -> R {
    let Some(key) = live_key() else {
        return read(&live_doc::calendar(None));
    };
    SETTINGS.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|(at, _)| *at != key) {
            *cached = Some((key, live_doc::calendar(live_text().as_deref())));
        }
        read(&cached.as_ref().expect("just filled").1)
    })
}

fn access_now() -> Access {
    if !bay_platform::capabilities::CURRENT.system_calendar {
        return Access::Restricted;
    }
    if fixture_mode() {
        return Access::Fixture;
    }
    match system_calendar::calendar_access() {
        CalendarAccess::Full => Access::Full,
        CalendarAccess::WriteOnly => Access::WriteOnly,
        CalendarAccess::Denied => Access::Denied,
        CalendarAccess::Restricted => Access::Restricted,
        CalendarAccess::NotAsked => Access::NotAsked,
    }
}

/// The worker returns owned values only. EventKit objects stay on the native side.
fn read(
    access: Access,
    launched_at: f64,
    hidden: &[String],
    now: f64,
) -> (Vec<SystemCalendar>, Vec<CalendarEvent>) {
    if access == Access::Fixture {
        let text = data_dir().and_then(|d| d.read(meetings::FIXTURE_DOC).ok().flatten());
        let (calendars, mut events) = meetings::fixture(text.as_deref(), launched_at);
        let ids = meetings::visible_calendars(&calendars, hidden);
        events.retain(|e| ids.contains(&e.calendar_id));
        return (calendars, events);
    }
    let calendars: Vec<SystemCalendar> = system_calendar::calendars()
        .into_iter()
        .filter_map(|c| serde_json::from_value(c).ok())
        .collect();
    let ids = meetings::visible_calendars(&calendars, hidden);
    let mut events: Vec<CalendarEvent> = if ids.is_empty() {
        Vec::new()
    } else {
        let (start, _) = meetings::day_bounds(now);
        serde_json::from_str(&system_calendar::calendar_events(
            start,
            now + meetings::CALENDAR_HORIZON_MS,
            &ids,
        ))
        .unwrap_or_default()
    };
    events.sort_by(|a, b| a.start.total_cmp(&b.start));
    (calendars, events)
}

fn start_read(cal: &mut Calendar, now: f64, cx: &mut App) {
    let access = access_now();
    cal.access = access;
    cal.next_refresh = f64::INFINITY;
    if !access.connected() {
        cal.calendars.clear();
        cal.events.clear();
        cal.alert = None;
        cal.next_check = 0.;
        return;
    }
    if cal.loading {
        cal.read_again = true;
        return;
    }
    cal.loading = true;
    cal.hidden = with_settings(|s| s.hidden_calendar_ids.clone());
    let hidden = cal.hidden.clone();
    let launched_at = cal.launched_at;
    let period = bay_host::host(cx).sharing_period();
    let fetch = cx.background_executor().spawn(async move {
        let start = std::time::Instant::now();
        let data = read(access, launched_at, &hidden, now);
        (data, start.elapsed())
    });
    cx.spawn(async move |cx| {
        let ((calendars, events), elapsed) = fetch.await;
        cx.update(|cx| {
            CALENDAR.with_borrow_mut(|cal| {
                cal.loading = false;
                let again = std::mem::take(&mut cal.read_again);
                // Never publish an answer for revoked access or a superseded selection.
                if again
                    || cal.next_refresh.is_finite()
                    || access_now() != access
                    || cal.access != access
                    || with_settings(|s| s.hidden_calendar_ids != cal.hidden)
                {
                    cal.next_refresh = 0.;
                } else {
                    cal.calendars = calendars;
                    cal.events = events;
                    cal.next_refresh = now + REFRESH_EVERY_MS;
                }
                // Re-evaluate alerts, Join Meeting and badges with the current clock.
                cal.next_check = 0.;
            });
            let host = bay_host::host(cx);
            host.kick_tick();
            if access == Access::Full && elapsed.as_millis() >= 50 {
                host.finished(period, bay_host::FeatureOutcome::SlowCalendarRead);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Reads the calendar now (refreshCalendar): the preview's Refresh.
fn refresh(now: f64, cx: &mut App) {
    CALENDAR.with_borrow_mut(|cal| {
        cal.next_refresh = now;
    });
    bay_host::host(cx).kick_tick();
    cx.refresh_windows();
}

/// Settings uses the same snapshot as the preview. A grant from System
/// Settings can arrive while the disconnected calendar has no scheduled read.
pub fn settings_calendars(cx: &App) -> (bool, Vec<serde_json::Value>) {
    let access = access_now();
    CALENDAR.with_borrow_mut(|cal| {
        if access != cal.access {
            cal.next_refresh = 0.;
            bay_host::host(cx).kick_tick();
        }
        let calendars = if access.connected() && access == cal.access {
            cal.calendars
                .iter()
                .filter_map(|c| serde_json::to_value(c).ok())
                .collect()
        } else {
            Vec::new()
        };
        (access == Access::Fixture, calendars)
    })
}

pub fn next_due() -> Option<f64> {
    if !bay_platform::capabilities::CURRENT.system_calendar {
        return None;
    }
    with(|cal| {
        let mut due = cal.next_refresh.min(cal.next_sweep);
        if cal.access.connected()
            || !cal.events.is_empty()
            || cal.alert.is_some()
            || cal.joinable.is_some()
        {
            due = due.min(cal.next_check);
        }
        due.is_finite().then_some(due)
    })
}

/// The shell's tick: the reads when due, the alert and the badges' minute, and the sweep of the call groups. True
/// when the store changed, or the meeting Join Meeting joins did (the menu follows the store).
pub fn tick(b: &mut Browser, cx: &mut App) -> bool {
    if !bay_platform::capabilities::CURRENT.system_calendar {
        return false;
    }
    let now = b.now();
    let mut redraw = false;
    let mut changed = false;
    CALENDAR.with_borrow_mut(|cal| {
        if cal.launched_at == 0. {
            cal.launched_at = now;
        }
        if now < cal.next_check && now < cal.next_refresh && now < cal.next_sweep {
            return;
        }
        let doc = live_text();
        if now >= cal.next_check {
            cal.next_check = now + CHECK_EVERY_MS;
            // While connected, access taken, a change in the calendar or calendars shown or hidden read it again.
            // Without access nothing is asked of the Mac: connecting reads it (calendarService's refreshes).
            if cal.access.connected()
                && (access_now() != cal.access
                    || system_calendar::calendar_changed()
                    || with_settings(|s| s.hidden_calendar_ids != cal.hidden))
            {
                cal.next_refresh = now;
            }
            let alert = meetings::alert_event(&cal.events, now, doc.as_deref());
            if alert.as_ref().map(|e| &e.occurrence) != cal.alert.as_ref().map(|e| &e.occurrence) {
                cal.alert = alert;
                redraw = true;
            }
            // The badges' minutes and the preview's times, while there are meetings to time.
            let minute = (now / 60_000.).floor() as i64;
            redraw |= minute != cal.minute && !cal.events.is_empty();
            cal.minute = minute;
            // Join Meeting's title and state follow the meeting it would join.
            let joinable =
                meetings::joinable_meeting(&cal.events, now, meetings::JOINABLE_BEFORE_MS)
                    .map(|e| e.occurrence.clone());
            if joinable != cal.joinable {
                cal.joinable = joinable;
                changed = true;
            }
        }
        if now >= cal.next_refresh {
            start_read(cal, now, cx);
            redraw = true;
        }
        if now >= cal.next_sweep {
            cal.next_sweep = now + meeting_groups::SWEEP_EVERY_MS;
            let mut groups = live_doc::meeting_groups(doc.as_deref());
            if !groups.is_empty() {
                let out = meeting_groups::sweep(b, &mut groups, now);
                if out.groups {
                    write_groups(b, &groups);
                }
                changed |= out.store;
            }
        }
    });
    if redraw {
        cx.refresh_windows();
    }
    changed
}

fn write_groups(b: &Browser, groups: &MeetingGroups) {
    let groups = meeting_groups::regular_groups(b, groups);
    if let Err(error) = change_live(|doc| live_doc::with_meeting_groups(doc, &groups)) {
        eprintln!("bay: live.json couldn't be saved: {error}");
    }
}

/// Whether the tab group is a call's.
pub fn is_meeting_group(group_id: &str) -> bool {
    live_doc::meeting_groups(live_text().as_deref()).contains_key(group_id)
}

/// The store changed (startMeetingGroups' watcher): a call's tab joins its group, the links it opens join it too, and
/// a calendar just made a favorite offers the alerts.
pub fn follow(b: &mut Browser, cx: &mut App) {
    if !bay_platform::capabilities::CURRENT.system_calendar {
        return;
    }
    if !CALENDAR.with_borrow(|cal| meeting_groups::tabs_moved(b, cal.seen.as_ref())) {
        return;
    }
    let doc = live_text();
    let mut groups = live_doc::meeting_groups(doc.as_deref());
    let prompted = with_settings(|s| s.prompted);
    let out = CALENDAR.with_borrow_mut(|cal| {
        meeting_groups::follow(b, &mut groups, &mut cal.seen, &cal.events, prompted)
    });
    if out.groups {
        write_groups(b, &groups);
    }
    if out.offer_alerts.is_some() {
        offer_alerts(bay_host::host(cx).as_ref(), cx);
    }
}

/// "Show meeting alerts?" (offerAlerts): Show Alerts connects the calendar, Don't Show turns them off. Asked once. A test instance (BAY_BACKGROUND) never shows it.
fn offer_alerts(host: &dyn AppHost, cx: &mut App) {
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        return;
    }
    if change_live(|doc| live_doc::with_calendar(doc, serde_json::json!({ "prompted": true })))
        .is_err()
    {
        // An answer couldn't be kept either.
        return;
    }
    let mut options = bay_runtime::prompts::dialog::ConfirmOptions::new(
        "Show meeting alerts?",
        "Bay can tell you when a meeting is about to start. You choose how early in Settings.",
        "Show Alerts",
    );
    options.cancel_title = Some("Don’t Show".to_owned());
    host.confirm(
        options,
        cx,
        Box::new(|confirmed, _, cx| {
            if !confirmed {
                change_live_for_person(cx, |doc| {
                    live_doc::with_calendar(doc, serde_json::json!({ "alertLead": "never" }))
                });
                return;
            }
            connect(cx);
        }),
    );
}

/// The clock's time now, in milliseconds since the epoch.
fn wall_now() -> f64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}

/// Asks the Mac for Calendar access (connectCalendar; macOS shows its prompt), then reads the calendar.
fn connect(cx: &mut App) {
    let (tx, rx) = futures::channel::oneshot::channel::<bool>();
    system_calendar::request_calendar_access(move |granted| {
        let _ = tx.send(granted);
    });
    cx.spawn(async move |cx| {
        let _ = rx.await;
        cx.update(|cx| {
            refresh(wall_now(), cx);
        });
    })
    .detach();
}

/// Joins a meeting (joinEvent): its call in `window` (else the front main window), grouped, with the invitation's
/// other links when `open_all`; its alert goes.
fn join(
    host: &dyn AppHost,
    window: Option<String>,
    event: &CalendarEvent,
    open_all: bool,
    cx: &mut App,
) {
    let Some((url, _)) = meetings::join_link(event) else {
        return;
    };
    let joined = host.edit(cx, |b| {
        let window = window
            .filter(|id| meeting_groups::is_main(b, id))
            .or_else(|| meeting_groups::front_window(b))
            .unwrap_or_else(|| b.create_window(CreateWindow::default()));
        join_in(b, &window, event, &url, open_all)
    });
    if joined {
        dismiss(event, cx);
    }
}

fn join_in(
    b: &mut Browser,
    window: &str,
    event: &CalendarEvent,
    url: &str,
    open_all: bool,
) -> bool {
    let doc = live_text();
    let mut groups = live_doc::meeting_groups(doc.as_deref());
    if meeting_groups::join_meeting(b, &mut groups, window, event, url, open_all).is_none() {
        return false;
    }
    write_groups(b, &groups);
    true
}

/// The meeting ⌃⌘J would join now (meetingToJoin).
pub fn meeting_to_join(now: f64) -> Option<CalendarEvent> {
    with(|cal| meetings::joinable_meeting(&cal.events, now, meetings::JOINABLE_BEFORE_MS).cloned())
}

/// ⌃⌘J (joinMeetingNow): joins the meeting on now, or about to start, in the front main window (a new one when there's
/// none). False when there's no such meeting.
pub fn join_now(b: &mut Browser, cx: &mut App) -> bool {
    let window = meeting_groups::front_window(b);
    join_now_in(b, window, cx)
}

/// Joins in an exact main window. A missing, private or Little Bay origin opens a new main window, never the front
/// one.
pub fn join_now_in(b: &mut Browser, window: Option<String>, cx: &mut App) -> bool {
    let Some(event) = meeting_to_join(b.now()) else {
        return false;
    };
    let Some((url, _)) = meetings::join_link(&event) else {
        return false;
    };
    let window = window
        .filter(|id| meeting_groups::is_main(b, id))
        .unwrap_or_else(|| b.create_window(CreateWindow::default()));
    if !join_in(b, &window, &event, &url, false) {
        return false;
    }
    dismiss(&event, cx);
    true
}

/// Dismisses a meeting's alert (dismiss): it doesn't come again.
fn dismiss(event: &CalendarEvent, cx: &mut App) {
    let Some(doc) = change_live_for_person(cx, |doc| {
        live_doc::with_dismissed_alert(doc, &event.occurrence)
    }) else {
        return;
    };
    let now = wall_now();
    CALENDAR.with_borrow_mut(|cal| cal.alert = meetings::alert_event(&cal.events, now, Some(&doc)));
    cx.refresh_windows();
}

/// A favorite on a calendar site (useIsCalendarTab's and NextMeetingBadge's test).
fn is_calendar_favorite(tab: &Tab) -> bool {
    tab.pinned && meetings::is_calendar_url(tab.pinned_url.as_deref().unwrap_or(&tab.url))
}

/// The calendar favorite's badge (NextMeetingBadge): "Now", or the time to the next meeting within the hour, when
/// the setting is on.
pub fn badge_text(tab: &Tab, now: f64) -> Option<String> {
    if !is_calendar_favorite(tab) || !with_settings(|s| s.show_time_to_next) {
        return None;
    }
    with(|cal| meetings::badge_text(&cal.events, now, 60. * 60_000.))
}
