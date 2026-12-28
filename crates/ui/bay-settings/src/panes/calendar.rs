//! Settings › Extensions & Apps › Calendar: access to the Mac's calendars, meeting alerts, the pinned calendar's
//! preview and badge, meeting tab groups, and which calendars count. The calendar's settings live in live.json, beside
//! the live folders.

use super::kit;
use crate::SettingsWindow;
use crate::controls::{
    Choice, Title, empty_row, group, row, section_header, setting_toggle, switch_row, text_in,
};
use bay_platform::calendar::{self as system_calendar, CalendarAccess};
use bay_runtime::live_doc::{self, ALERT_LEADS, CalendarSettings};
use bay_runtime::settings_nav::Setting;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::color;
use bay_widgets::ui::{Checkbox, Row, ink};
use gpui::{AnyElement, App, Context, SharedString, div, prelude::*, px};
use serde_json::{Value, json};

/// The data folder's live.json, when the app has a data folder.
pub(super) fn live_text() -> Option<String> {
    let dir = bay_platform::data_dir()?;
    dir.read(live_doc::LIVE_DOC).ok().flatten()
}

/// Changes live.json (nothing without a data folder).
fn change_live(cx: &mut App, edit: impl FnOnce(Option<&str>) -> String) {
    if let Some(dir) = bay_platform::data_dir()
        && let Err(error) = dir.change_object(live_doc::LIVE_DOC, edit)
    {
        bay_host::not_saved(
            live_doc::LIVE_DOC,
            "Couldn’t save your calendar settings",
            &error,
            cx,
        );
    }
    cx.refresh_windows();
}

/// Changes the calendar's settings (updateCalendarSettings).
fn update(patch: Value, cx: &mut App) {
    change_live(cx, |doc| live_doc::with_calendar(doc, patch));
}

/// A row whose switch turns one of the calendar's settings on and off.
fn toggle(
    roles: &Roles,
    id: &'static str,
    title: impl Into<Title>,
    description: &str,
    on: bool,
    key: &'static str,
) -> AnyElement {
    switch_row(
        roles,
        id,
        title,
        Some(description),
        on,
        true,
        move |_, _, cx| update(json!({ key: !on }), cx),
    )
}

/// The Calendar preview switch Tabs › Previews lists too (CalendarPreviewToggle).
pub(super) fn preview_toggle(roles: &Roles) -> AnyElement {
    let on = live_doc::calendar(live_text().as_deref()).show_preview;
    toggle(
        roles,
        "setting-calendarPreviewTabs",
        "Calendar",
        "Today’s events, with Join.",
        on,
        "showPreview",
    )
}

fn access_row(access: CalendarAccess, count: usize, fixture: bool, roles: &Roles) -> AnyElement {
    let connected = access == CalendarAccess::Full;
    let denied = matches!(access, CalendarAccess::Denied | CalendarAccess::Restricted);
    let text = if fixture {
        "Development build: using calendar-fixture.json".to_owned()
    } else if connected {
        format!(
            "Connected · {}",
            if count == 1 {
                "1 calendar".to_owned()
            } else {
                format!("{count} calendars")
            }
        )
    } else if denied {
        "Bay isn’t allowed to read your calendars. Allow it in System Settings › Privacy & Security › Calendars.".to_owned()
    } else {
        "Not connected".to_owned()
    };
    let control = if denied {
        Some(kit::action(
            "calendar-settings",
            "Open System Settings",
            kit::Kind::Normal,
            true,
            roles,
            |_, _, _| {
                bay_platform::desktop::open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
                    |_| (),
                );
            },
        ))
    } else if !connected {
        Some(kit::action(
            "calendar-connect",
            "Connect Calendar…",
            kit::Kind::Main,
            true,
            roles,
            |_, _, cx| {
                let (tx, rx) = futures::channel::oneshot::channel::<bool>();
                // macOS asks the person; the pane shows what came of it.
                system_calendar::request_calendar_access(move |granted| {
                    let _ = tx.send(granted);
                });
                cx.spawn(async move |cx| {
                    let _ = rx.await;
                    cx.update(|cx| cx.refresh_windows());
                })
                .detach();
            },
        ))
    } else {
        None
    };
    row(roles, Setting::CalendarAccess, Some(&text), control)
}

/// One of the calendar lists (CalendarList): a heading, then each calendar's colour, checkbox and account.
fn calendar_list(
    title: &str,
    calendars: &[&Value],
    settings: &CalendarSettings,
    roles: &Roles,
) -> AnyElement {
    let rows = calendars.iter().map(|cal| {
        let id = cal
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = cal
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let account = cal
            .get("account")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let tint = cal
            .get("color")
            .and_then(Value::as_str)
            .map_or(ink(roles.icon), color);
        let shown = !settings.hidden_calendar_ids.contains(&id);
        let check = Checkbox::new(
            SharedString::from(format!("calendar-{id}")),
            name,
            shown,
            roles,
        )
        .on_click(move |_, _, cx| {
            change_live(cx, |doc| live_doc::with_calendar_hidden(doc, &id, shown));
        });
        Row::new("", roles)
            .icon(
                div()
                    .flex_none()
                    .size(px(space::ITEM))
                    .rounded_full()
                    .bg(tint),
            )
            .content(check)
            .when(!account.is_empty(), |row| {
                row.control(kit::description(roles, account, None))
            })
            .into_any_element()
    });
    div()
        .pt(px(space::ITEM))
        .flex()
        .flex_col()
        .child(
            text_in(TextRole::Support, roles.text_second)
                .px(px(space::ROW))
                .child(SharedString::from(title.to_owned())),
        )
        .children(rows)
        .into_any_element()
}

/// The page.
pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let settings = live_doc::calendar(live_text().as_deref());
    // The development fixture's calendars stand in for the Mac's.
    let fixture = view.host.calendar_fixture();
    let is_fixture = fixture.is_some();
    let (access, calendars) = match fixture {
        Some(list) => (CalendarAccess::Full, list),
        None => (
            system_calendar::calendar_access(),
            system_calendar::calendars(),
        ),
    };
    let lead = {
        let options = ALERT_LEADS
            .iter()
            .flat_map(|(v, t)| {
                let line = (*v == "start").then_some(Choice::Separator);
                line.into_iter()
                    .chain([Choice::Option((*v).to_owned(), (*t).to_owned())])
            })
            .collect();
        kit::pop_up_control(
            "calendar-lead",
            "Show next meeting alert",
            options,
            &settings.alert_lead,
            roles,
            |v, cx| update(json!({ "alertLead": v }), cx),
        )
        .into_any_element()
    };
    let mode = kit::pop_up_control(
        "calendar-mode",
        "Show alerts",
        vec![
            Choice::Option("always".into(), "Always".into()),
            Choice::Option("activeOnly".into(), "Only when active".into()),
        ],
        &settings.alert_condition,
        roles,
        |v, cx| update(json!({ "alertCondition": v }), cx),
    )
    .disabled(settings.alert_lead == "never")
    .into_any_element();
    let mut out = vec![
        section_header(
            roles,
            "Your day in Bay",
            Some(
                "Pin Google Calendar, Outlook, iCloud or Notion Calendar, and hover it to see your day. Events come from the Calendar app.",
            ),
        ),
        group(
            roles,
            vec![access_row(access, calendars.len(), is_fixture, roles)],
        ),
        section_header(roles, "Meeting alerts", None),
        group(
            roles,
            vec![
                row(roles, Setting::CalendarAlertLead, None, Some(lead)),
                row(
                    roles,
                    Setting::CalendarAlertMode,
                    Some("Always also uses Notification Center while you’re in another app."),
                    Some(mode),
                ),
            ],
        ),
        section_header(roles, "Pinned calendar", None),
        group(
            roles,
            vec![
                toggle(
                    roles,
                    "setting-calendarPreview",
                    Setting::CalendarPreview,
                    "Hover the tab to see the rest of your day.",
                    settings.show_preview,
                    "showPreview",
                ),
                toggle(
                    roles,
                    "setting-calendarTimeToNext",
                    Setting::CalendarTimeToNext,
                    "A badge on the tab in the hour before a meeting.",
                    settings.show_time_to_next,
                    "showTimeToNext",
                ),
            ],
        ),
        section_header(roles, "Meetings", None),
        group(
            roles,
            vec![setting_toggle(
                &view.host,
                roles,
                "autoGroupMeetingTabs",
                "Automatically group tabs for meetings",
                Some("A call gets its own tab group, with the links you open from it."),
                cx,
            )],
        ),
    ];
    let owned = |c: &&Value| c.get("owned").and_then(Value::as_bool) == Some(true);
    let mine: Vec<&Value> = calendars.iter().filter(owned).collect();
    let others: Vec<&Value> = calendars.iter().filter(|c| !owned(c)).collect();
    if !calendars.is_empty() {
        let mut lists = Vec::new();
        if !mine.is_empty() {
            lists.push(calendar_list("My calendars", &mine, &settings, roles));
        }
        if !others.is_empty() {
            lists.push(calendar_list("Other calendars", &others, &settings, roles));
        }
        out.push(section_header(
            roles,
            "Calendars that count",
            Some("Meetings from unchecked calendars don’t show or alert."),
        ));
        out.push(group(roles, lists));
    } else if access == CalendarAccess::Full {
        out.push(section_header(roles, "Calendars that count", None));
        out.push(group(
            roles,
            vec![empty_row(
                roles,
                "No calendars found",
                Some("Add an account in the Calendar app."),
            )],
        ));
    }
    out
}
