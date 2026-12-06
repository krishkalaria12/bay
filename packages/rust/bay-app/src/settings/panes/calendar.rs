//! Settings › Calendar (components/settings/panes/Calendar.tsx): access to the Mac's calendars, meeting alerts, the
//! pinned calendar's preview and badge, meeting tab groups, and which calendars count. The calendar's settings live in
//! live.json (activity/activityStore.ts), beside the live folders.

use crate::platform::calendar::{self as system_calendar, CalendarAccess};
use bay_runtime::live_doc::{self, ALERT_LEADS, CalendarSettings};
use bay_theme::Theme;
use bay_widgets::color;
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use serde_json::{Value, json};

use super::parts::{self, Choice, push_button, rich_row};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, setting_toggle, toggle};

/// The data folder's live.json, when the app has a data folder.
pub(super) fn live_text() -> Option<String> {
    let dir = crate::app::data_dir()?;
    dir.read(live_doc::LIVE_DOC).ok().flatten()
}

/// Writes live.json whole (nothing without a data folder).
pub(super) fn write_live(text: &str) {
    if let Some(dir) = crate::app::data_dir()
        && let Err(error) = dir.write(live_doc::LIVE_DOC, text)
    {
        eprintln!("bay: live.json couldn't be saved: {error}");
    }
}

/// Changes the calendar's settings (updateCalendarSettings).
fn update(patch: Value, cx: &mut App) {
    write_live(&live_doc::with_calendar(live_text().as_deref(), patch));
    cx.refresh_windows();
}

fn switch(id: &'static str, on: bool, key: &'static str, theme: &Theme) -> AnyElement {
    toggle(id, on, false, theme)
        .aria_label(match id {
            "setting-calendarPreviewTabs" => "Calendar",
            "setting-calendarTimeToNext" => "Show time to next meeting",
            _ => "Show calendar preview",
        })
        .on_click(move |_, _, cx| update(json!({ key: !on }), cx))
        .into_any_element()
}

/// The Calendar preview switch Tabs › Previews lists too (CalendarPreviewToggle).
pub(super) fn preview_toggle(theme: &Theme) -> AnyElement {
    let on = live_doc::calendar(live_text().as_deref()).show_preview;
    row(
        theme,
        "Calendar",
        Some("Today's events, with Join."),
        Some(switch(
            "setting-calendarPreviewTabs",
            on,
            "showPreview",
            theme,
        )),
    )
}

fn access_row(access: CalendarAccess, count: usize, fixture: bool, theme: &Theme) -> AnyElement {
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
        "Bay isn't allowed to read your calendars. Allow it in System Settings › Privacy & Security › Calendars.".to_owned()
    } else {
        "Not connected".to_owned()
    };
    let control = if denied {
        Some(push_button(
            "calendar-settings",
            "Open System Settings",
            false,
            false,
            theme,
            |_, _| {
                crate::platform::desktop::open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
                    |_| (),
                );
            },
        ))
    } else if !connected {
        Some(push_button(
            "calendar-connect",
            "Connect Calendar…",
            true,
            false,
            theme,
            |_, cx| {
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
    row(theme, "Calendar access", Some(&text), control)
}

/// One of the calendar lists (CalendarList): a heading, then each calendar's colour, checkbox and account.
fn calendar_list(
    title: &str,
    calendars: &[&Value],
    settings: &CalendarSettings,
    theme: &Theme,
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
            .unwrap_or("#8E8E93")
            .to_owned();
        let shown = !settings.hidden_calendar_ids.contains(&id);
        let check = div()
            .id(SharedString::from(format!("calendar-{id}")))
            .role(gpui::Role::CheckBox)
            .aria_label(SharedString::from(name.clone()))
            .aria_toggled(if shown {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(true)
            .keyboard_click_on_key_down()
            .on_focus_visible_paint(crate::settings::focus_ring::painter(theme.dark))
            .flex()
            .items_center()
            .gap(px(7.))
            .on_click({
                let id = id.clone();
                move |_, _, cx| {
                    write_live(&live_doc::with_calendar_hidden(
                        live_text().as_deref(),
                        &id,
                        shown,
                    ));
                    cx.refresh_windows();
                }
            })
            .child(crate::pages::checkbox_mark(
                SharedString::from(format!("calendar-box-{id}")),
                shown,
                theme,
            ))
            .child(SharedString::from(name));
        div()
            .flex()
            .items_center()
            .pl(px(12.))
            .child(div().size(px(10.)).rounded(px(3.)).bg(color(&tint)))
            .child(div().flex_1().child(rich_row(
                theme,
                check,
                (!account.is_empty()).then(|| parts::description(theme, account, None)),
                Vec::new(),
            )))
            .into_any_element()
    });
    div()
        .py(px(6.))
        .flex()
        .flex_col()
        .child(
            div()
                .ml(px(12.))
                .mb(px(2.))
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(title.to_owned())),
        )
        .children(rows)
        .into_any_element()
}

/// Settings › Calendar (CalendarPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let settings = live_doc::calendar(live_text().as_deref());
    // The development fixture's calendars stand in for the Mac's (crate::calendar).
    let fixture = crate::calendar::with(|c| {
        (c.access == crate::calendar::Access::Fixture).then(|| c.calendars.clone())
    });
    let is_fixture = fixture.is_some();
    let (access, calendars) = match fixture {
        Some(list) => (
            CalendarAccess::Full,
            list.iter()
                .filter_map(|c| serde_json::to_value(c).ok())
                .collect(),
        ),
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
        parts::pop_up(
            "calendar-lead",
            options,
            &settings.alert_lead,
            170.,
            false,
            theme,
            |v, cx| update(json!({ "alertLead": v }), cx),
        )
    };
    let mode = parts::pop_up(
        "calendar-mode",
        vec![
            Choice::Option("always".into(), "Always".into()),
            Choice::Option("activeOnly".into(), "Only When Active".into()),
        ],
        &settings.alert_condition,
        170.,
        settings.alert_lead == "never",
        theme,
        |v, cx| update(json!({ "alertCondition": v }), cx),
    );
    let mut out = vec![
        section_header(
            theme,
            "Live Calendar",
            Some(
                "Pin Google Calendar, Outlook, iCloud or Notion Calendar to see your day when you hover it, a countdown to your next meeting, and alerts with a Join button before meetings start. Events come from the Calendar app's accounts.",
            ),
        ),
        group(
            theme,
            vec![access_row(access, calendars.len(), is_fixture, theme)],
        ),
        section_header(theme, "Meeting alerts", None),
        group(
            theme,
            vec![
                row(theme, "Show next meeting alert", None, Some(lead)),
                row(
                    theme,
                    "Show alerts",
                    Some(
                        "With Always, alerts also appear in Notification Center while you're in another app.",
                    ),
                    Some(mode),
                ),
            ],
        ),
        section_header(theme, "Pinned calendar", None),
        group(
            theme,
            vec![
                row(
                    theme,
                    "Show calendar preview",
                    Some("Hover a pinned calendar tab to see the rest of your day."),
                    Some(switch(
                        "setting-calendarPreview",
                        settings.show_preview,
                        "showPreview",
                        theme,
                    )),
                ),
                row(
                    theme,
                    "Show time to next meeting",
                    Some("A badge on the pinned calendar tab within the hour before a meeting."),
                    Some(switch(
                        "setting-calendarTimeToNext",
                        settings.show_time_to_next,
                        "showTimeToNext",
                        theme,
                    )),
                ),
            ],
        ),
        section_header(theme, "Meetings", None),
        group(
            theme,
            vec![setting_toggle(
                &view.shell,
                theme,
                "autoGroupMeetingTabs",
                "Automatically group tabs for meetings",
                Some(
                    "Joining a call makes a tab group for it; links you open from the meeting join the group.",
                ),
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
            lists.push(calendar_list("My Calendars", &mine, &settings, theme));
        }
        if !others.is_empty() {
            lists.push(calendar_list("Other Calendars", &others, &settings, theme));
        }
        out.push(section_header(
            theme,
            "Active calendars",
            Some("Meetings from unchecked calendars don't show or alert."),
        ));
        out.push(group(theme, lists));
    } else if access == CalendarAccess::Full {
        out.push(
            div()
                .mt(px(12.))
                .text_size(px(12.))
                .text_color(color(&theme.text_secondary))
                .child("No calendars found. Add accounts in the Calendar app.")
                .into_any_element(),
        );
    }
    out
}
