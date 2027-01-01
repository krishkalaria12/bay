//! The app's notifications (lib/webNotifications.ts, notificationService.ts and activity/meetingAlerts.ts): a page's
//! notification posted through macOS once the app may, taken down when the page closes it, a click bringing the page
//! forward and the page told; and a meeting's alert in Notification Center while Bay is in the background. The work is
//! bay_runtime::notifications'; macOS is reached through the Swift library's NotificationHub (a stand-in that writes
//! down what it would do in a test instance).

use std::cell::{Cell, RefCell};

use crate::platform::notifications as engine;
use crate::platform::services::{self, Event, Verb};
use bay_runtime::notifications::{
    MeetingNotes, Permission, PermissionStep, Response, Show, Shown, WebNotification,
    permission_step, post_options, settings_question,
};
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::{App, AsyncApp, Context, Entity};
use serde_json::{Value, json};

use super::files::ask;
use crate::app::{Shell, update_store};

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
    static MEETINGS: RefCell<MeetingNotes> = RefCell::default();
    /// The meetings posted, so a dismissed alert takes its notification down.
    static POSTED_MEETINGS: RefCell<Vec<(String,f64)>> = RefCell::default();
    /// Whether the app is active (meetingAlerts.ts appActive).
    static ACTIVE: Cell<bool> = const { Cell::new(true) };
    /// When the tick last read live.json for the meeting alert.
    static LOOKED: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

pub fn start(shell: &Entity<Shell>, cx: &mut App) {
    services::call(Verb::NotificationsStart, &json!({}), |_| {});
    let (to, mut responses) = mpsc::unbounded::<Value>();
    services::subscribe(Event::NotificationsResponse, move |payload| {
        let _ = to.unbounded_send(payload);
    });
    let shell = shell.clone();
    cx.spawn(async move |cx| {
        while let Some(payload) = responses.next().await {
            let response: Response = serde_json::from_value(payload).unwrap_or_default();
            cx.update(|cx| respond(&shell, &response, cx));
        }
    })
    .detach();
}

/// The app became active or went to the background.
pub fn set_active(active: bool) {
    ACTIVE.set(active);
}

// MARK: A page's notifications

/// A page view's event, when it's a notification's: one to show ("notification") or to take down
/// ("notificationClose").
pub fn page_event(
    shell: &mut Shell,
    tab_id: &str,
    name: &str,
    payload: &Value,
    cx: &mut Context<Shell>,
) {
    match name {
        "notification" => {
            let n: WebNotification = serde_json::from_value(payload.clone()).unwrap_or_default();
            match SHOWN.with_borrow_mut(|s| s.show(&shell.store, tab_id, &n)) {
                // A private window's: the page hears it closed.
                Show::Dismiss => {
                    if let Some(live) = shell.live(tab_id) {
                        engine::notification_action(live.page(), &n.id, "close");
                    }
                }
                Show::Post { id, window_id } => {
                    let tab_id = tab_id.to_owned();
                    cx.spawn(async move |_, cx| {
                        let allowed = ensure_permission(Some(window_id.clone()), cx).await;
                        // The page closed it, or the notification was replaced, while the permission was asked for.
                        if !allowed || !SHOWN.with_borrow(|s| s.current(&id, &n.id)) {
                            return;
                        }
                        let options = post_options(&n, &id, &tab_id, &window_id);
                        ask(Verb::NotificationsPost, options).await;
                    })
                    .detach();
                }
            }
        }
        "notificationClose" => {
            let engine_id = payload["id"].as_str().unwrap_or_default();
            let ids = SHOWN.with_borrow_mut(|s| s.close(engine_id));
            if !ids.is_empty() {
                services::call(Verb::NotificationsRemove, &json!({ "ids": ids }), |_| {});
            }
        }
        _ => {}
    }
}

/// Whether the app may show notifications, asking macOS (or the user, once, about System Settings) if it may not.
pub async fn ensure_permission(window_id: Option<String>, cx: &mut AsyncApp) -> bool {
    // Linux has no app notification permission API; native posting checks daemon availability.
    if cfg!(target_os = "linux") {
        return true;
    }
    let status = ask(Verb::NotificationsPermission, json!({})).await;
    let status = Permission::parse(status.as_str().unwrap_or_default());
    match SHOWN.with_borrow_mut(|s| permission_step(status, &mut s.asked)) {
        PermissionStep::Allowed => true,
        PermissionStep::Refused => false,
        PermissionStep::Request => {
            ask(Verb::NotificationsRequest, json!({})).await == Value::Bool(true)
        }
        PermissionStep::AskOnce => {
            let (tx, rx) = oneshot::channel();
            cx.update(|cx| {
                crate::prompts::confirm(settings_question(window_id.as_deref()), cx, |ok, _, _| {
                    let _ = tx.send(ok);
                })
            });
            if rx.await == Ok(true) {
                ask(Verb::NotificationsOpenSettings, json!({})).await;
            }
            false
        }
    }
}

/// A site was allowed to notify (answerPermission): the app makes sure it may.
pub fn permission_accepted(window_id: Option<String>, cx: &mut App) {
    cx.spawn(async move |cx| {
        ensure_permission(window_id, cx).await;
    })
    .detach();
}

/// What the user did with a notification: its page comes forward on a click, and hears it.
fn respond(shell: &Entity<Shell>, response: &Response, cx: &mut App) {
    let answer = SHOWN.with_borrow_mut(|s| s.respond(&shell.read(cx).store, response));
    if answer.tab.is_some() || answer.window.is_some() {
        update_store(shell, cx, |b| {
            if let Some(tab) = &answer.tab {
                b.activate(tab, None);
            }
            if let Some(window) = &answer.window {
                b.set_focused_window(window);
            }
        });
    }
    if let Some((tab, engine_id, action)) = &answer.tell
        && let Some(live) = shell.read(cx).live(tab)
    {
        engine::notification_action(live.page(), engine_id, action);
    }
}

// MARK: Meetings

pub fn tracking_meeting() -> bool {
    crate::calendar::with(|c| c.alert.is_some()) || !POSTED_MEETINGS.with_borrow(Vec::is_empty)
}

/// The shell's tick: the due meeting's alert goes to Notification Center while the app is in the background, and a
/// dismissed one's comes down.
pub fn tick() {
    // Nothing to post or take down, or looked at less than a second ago: live.json isn't read.
    if !tracking_meeting() {
        return;
    }
    let now = std::time::Instant::now();
    if LOOKED
        .get()
        .is_some_and(|at| now - at < std::time::Duration::from_secs(1))
    {
        return;
    }
    LOOKED.set(Some(now));
    let doc = crate::calendar::live_text();
    let settings = bay_runtime::live_doc::calendar(doc.as_deref());
    let alert = crate::calendar::with(|c| c.alert.clone());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64);
    let due = MEETINGS
        .with_borrow_mut(|m| m.due(alert.as_ref(), ACTIVE.get(), &settings.alert_condition, now));
    if let (Some(options), Some(event)) = (due, alert) {
        POSTED_MEETINGS.with_borrow_mut(|p| p.push((event.occurrence, event.end)));
        services::call(Verb::NotificationsPost, &options, |_| {});
    }
    let dismissed = bay_runtime::live_doc::dismissed_alerts(doc.as_deref());
    let gone: Vec<String> = POSTED_MEETINGS.with_borrow_mut(|p| {
        let (gone, kept) = p
            .drain(..)
            .partition(|(o, end)| now >= *end || dismissed.contains(o));
        *p = kept;
        gone.into_iter().map(|(id, _)| id).collect()
    });
    if !gone.is_empty() {
        let ids: Vec<String> = gone
            .iter()
            .map(|o| bay_runtime::notifications::meeting_id(o))
            .collect();
        services::call(Verb::NotificationsRemove, &json!({ "ids": ids }), |_| {});
    }
}

// MARK: Checks

/// `{"app": "mac", "area": "notifications", "do": …}`: "page" (a page's event), "respond" (as if the user did `action`
/// with `id`, `tabId`, `data`), "background"/"foreground" (the app's active state), "ensure" (the permission step, with `window`);
/// every answer carries what the stand-in wrote down.
#[cfg(feature = "harness")]
pub fn dev(command: &Value, shell: &Entity<Shell>, cx: &mut App) -> Value {
    match command["do"].as_str().unwrap_or_default() {
        "respond" => {
            let response: Response = serde_json::from_value(command.clone()).unwrap_or_default();
            respond(shell, &response, cx);
        }
        // As if the tab's page sent `event` (the engine's "notification" or "notificationClose") with `payload`.
        "page" => {
            let (tab, event) = (
                command["tab"].as_str().unwrap_or_default(),
                command["event"].as_str().unwrap_or_default(),
            );
            shell.update(cx, |s, cx| {
                page_event(s, tab, event, &command["payload"], cx)
            });
        }
        "background" => set_active(false),
        "foreground" => set_active(true),
        "ensure" => permission_accepted(command["window"].as_str().map(str::to_owned), cx),
        _ => {}
    }
    let store = &shell.read(cx).store;
    json!({
        "standIn": services::ask(Verb::NotificationsStandIn, &json!({})),
        "active": ACTIVE.get(),
        "focusedWindow": store.ui.focused_window_id,
    })
}
