//! The app's notifications (lib/notificationService.ts, webNotifications.ts and activity/meetingAlerts.ts): the ones a
//! site asks for, posted through macOS once the app may, a page's own close taking them down, and what the user did
//! with one told to the page; and a meeting's alert while Bay is in the background.

use std::collections::{HashMap, HashSet};

use bay_state::store::Browser;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::meetings::{self, CalendarEvent};
use crate::prompts::dialog::ConfirmOptions;

/// A page's notification (the host's "notification" event).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WebNotification {
    /// The engine's id: what the page knows it by.
    pub id: String,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub tag: String,
    pub silent: bool,
    pub origin: String,
}

/// The notification's id in Notification Center: one per tag and site, so a new one with the same tag replaces it.
pub fn mac_id(n: &WebNotification) -> String {
    if n.tag.is_empty() {
        format!("web:{}", n.id)
    } else {
        format!("web:{}#{}", n.origin, n.tag)
    }
}

/// What macOS says about the app's permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Provisional,
    Denied,
    NotDetermined,
}

impl Permission {
    /// An answer that can't be read is a refusal.
    pub fn parse(text: &str) -> Self {
        match text {
            "granted" => Self::Granted,
            "provisional" => Self::Provisional,
            "notDetermined" => Self::NotDetermined,
            _ => Self::Denied,
        }
    }
}

/// What to do about the permission before a notification is posted (ensurePermission).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionStep {
    Allowed,
    /// macOS hasn't asked yet: it asks now, and its answer is the answer.
    Request,
    /// Refused: the user is asked once whether to open System Settings.
    AskOnce,
    Refused,
}

/// The step for `status`; `asked` remembers that the one question about System Settings was asked.
pub fn permission_step(status: Permission, asked: &mut bool) -> PermissionStep {
    match status {
        Permission::Granted | Permission::Provisional => PermissionStep::Allowed,
        Permission::NotDetermined => PermissionStep::Request,
        Permission::Denied if *asked => PermissionStep::Refused,
        Permission::Denied => {
            *asked = true;
            PermissionStep::AskOnce
        }
    }
}

/// The question before System Settings opens.
pub fn settings_question(window_id: Option<&str>) -> ConfirmOptions {
    ConfirmOptions {
        title: "Bay Needs Notifications Permission".into(),
        message: Some(
            "You need to open System Settings to give Bay permission to show you Notifications."
                .into(),
        ),
        confirm_title: Some("Open System Settings".into()),
        cancel_title: Some("Not Now".into()),
        window_id: window_id.map(str::to_owned),
        ..Default::default()
    }
}

/// Where the app's notification settings are.
pub const SETTINGS_ADDRESS: &str = "x-apple.systempreferences:com.apple.preference.notifications";

/// What `Shown::show` decides about a page's notification.
#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    /// No tab, or a private window: the page hears its notification closed.
    Dismiss,
    /// It goes up once the permission is there: `id` is its Notification Center id.
    Post { id: String, window_id: String },
}

/// What the user did with a notification (the native side's response).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Response {
    pub id: String,
    /// "click" or "close".
    pub action: String,
    pub tab_id: Option<String>,
    pub window_id: Option<String>,
    pub data: Value,
}

/// What a response does in the app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    /// The tab comes forward.
    pub tab: Option<String>,
    /// Its window, or the notification's, is focused.
    pub window: Option<String>,
    /// The page hears (tab, its id for the notification, the action).
    pub tell: Option<(String, String, String)>,
}

/// The notifications the app has shown, by their own id: the engine's id is what a page knows.
#[derive(Default)]
pub struct Shown {
    shown: HashMap<String, String>,
    /// The question about System Settings was asked (once per run).
    pub asked: bool,
}

impl Shown {
    /// A page's notification: dismissed for a private window, else remembered until it's posted or taken down.
    pub fn show(&mut self, b: &Browser, tab_id: &str, n: &WebNotification) -> Show {
        let window = b.tabs.get(tab_id).and_then(|t| b.windows.get(&t.window_id));
        let Some(window) = window.filter(|w| !w.incognito) else {
            return Show::Dismiss;
        };
        let id = mac_id(n);
        self.shown.insert(id.clone(), n.id.clone());
        Show::Post {
            id,
            window_id: window.id.clone(),
        }
    }

    /// Whether the notification is still the one to post: the page didn't close it, or replace it, meanwhile.
    pub fn current(&self, id: &str, engine_id: &str) -> bool {
        self.shown.get(id).is_some_and(|e| e == engine_id)
    }

    /// The Notification Center ids to take down when the page closes its notification.
    pub fn close(&mut self, engine_id: &str) -> Vec<String> {
        let ids: Vec<String> = self
            .shown
            .iter()
            .filter(|(_, e)| *e == engine_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            self.shown.remove(id);
        }
        ids
    }

    /// What the user's click or close does (handleWebNotificationResponse, and the app's own notifications').
    pub fn respond(&mut self, b: &Browser, response: &Response) -> Answer {
        let click = response.action == "click";
        let tab = response.tab_id.as_ref().and_then(|t| b.tabs.get(t));
        if !response.id.starts_with("web:") {
            // The app's own: a click brings its tab, or its window, forward.
            let mut answer = Answer::default();
            if click {
                if let Some(tab) = tab {
                    answer.tab = Some(tab.id.clone());
                    answer.window = Some(tab.window_id.clone());
                } else {
                    answer.window = response
                        .window_id
                        .clone()
                        .filter(|w| b.windows.contains_key(w));
                }
            }
            return answer;
        }
        let engine_id = response.data["engineId"].as_str().map(str::to_owned);
        if let Some(engine_id) = &engine_id
            && self.current(&response.id, engine_id)
        {
            self.shown.remove(&response.id);
        }
        let Some(tab) = tab else {
            return Answer::default();
        };
        Answer {
            tab: click.then(|| tab.id.clone()),
            window: click.then(|| tab.window_id.clone()),
            tell: engine_id.map(|e| (tab.id.clone(), e, response.action.clone())),
        }
    }
}

/// The notification's options for the native side (postNotification): `icon` an address to fetch, if any.
pub fn post_options(n: &WebNotification, id: &str, tab_id: &str, window_id: &str) -> Value {
    let site = url::Url::parse(&n.origin)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| u.port().map_or(h.to_owned(), |p| format!("{h}:{p}")))
        })
        .unwrap_or_else(|| n.origin.clone());
    json!({
        "id": id,
        "title": n.title,
        "body": n.body,
        "subtitle": site,
        "silent": n.silent,
        "icon": n.icon.as_deref().filter(|i| !i.is_empty()),
        "tabId": tab_id,
        "windowId": window_id,
        "origin": n.origin,
        "dismissible": true,
        "data": { "engineId": n.id },
    })
}

/// A meeting's Notification Center id.
pub fn meeting_id(occurrence: &str) -> String {
    format!("meeting:{occurrence}")
}

/// The meetings already notified about, each once a run (meetingAlerts.ts check).
#[derive(Default)]
pub struct MeetingNotes {
    notified: HashSet<String>,
}

impl MeetingNotes {
    /// The notification for the due alert, when the app is in the background and the alert's condition is "always".
    pub fn due(
        &mut self,
        alert: Option<&CalendarEvent>,
        active: bool,
        condition: &str,
        now: f64,
    ) -> Option<Value> {
        let event = alert?;
        if active || condition != "always" || !self.notified.insert(event.occurrence.clone()) {
            return None;
        }
        let when = meetings::relative_time(event.start, now);
        let when = if when == "Now" {
            "Starting now".to_owned()
        } else if event.start < now {
            format!("Started {when}")
        } else {
            format!("Starts {when}")
        };
        let join = meetings::join_link(event)
            .map(|(_, provider)| format!(" · {}", meetings::join_title(Some(provider))))
            .unwrap_or_default();
        let title = if event.title.is_empty() {
            "Untitled event"
        } else {
            &event.title
        };
        Some(json!({
            "id": meeting_id(&event.occurrence),
            "title": title,
            "body": format!("{when}{join}"),
            "data": { "meeting": event.occurrence },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::CreateWindow;

    fn note(id: &str, tag: &str) -> WebNotification {
        WebNotification {
            id: id.into(),
            title: format!("Hello {id}"),
            tag: tag.into(),
            origin: "https://chat.example".into(),
            ..Default::default()
        }
    }

    fn browser(incognito: bool) -> (Browser, String) {
        let mut b = Browser::new(bay_state::store::resolve_typed);
        let w = b.create_window(CreateWindow {
            url: Some("https://chat.example/".into()),
            incognito,
            ..Default::default()
        });
        let tab = b.active_tab_id(&w, None).unwrap();
        (b, tab)
    }

    #[test]
    fn a_private_windows_notification_is_dismissed_not_posted() {
        let (b, tab) = browser(true);
        let mut shown = Shown::default();
        assert_eq!(shown.show(&b, &tab, &note("n1", "")), Show::Dismiss);
        assert_eq!(shown.show(&b, "gone", &note("n2", "")), Show::Dismiss);
        assert!(shown.close("n1").is_empty(), "nothing was remembered");
    }

    #[test]
    fn a_page_that_was_replaced_gets_no_late_notification() {
        let (b, tab) = browser(false);
        let mut shown = Shown::default();
        let Show::Post { id, window_id } = shown.show(&b, &tab, &note("early", "chat")) else {
            panic!("posted");
        };
        assert_eq!(id, "web:https://chat.example#chat");
        assert_eq!(window_id, b.tabs[&tab].window_id);
        // The same tag again before the first went up: only the later one is current.
        shown.show(&b, &tab, &note("late", "chat"));
        assert!(!shown.current(&id, "early"));
        assert!(shown.current(&id, "late"));
        let options = post_options(&note("late", "chat"), &id, &tab, &window_id);
        assert_eq!(options["title"], "Hello late");
        assert_eq!(options["subtitle"], "chat.example");
        assert_eq!(options["data"]["engineId"], "late");
        assert!(options["icon"].is_null());
    }

    #[test]
    fn the_permission_is_asked_for_once_and_a_refusal_is_not_asked_again() {
        let mut asked = false;
        assert_eq!(
            permission_step(Permission::parse("granted"), &mut asked),
            PermissionStep::Allowed
        );
        assert_eq!(
            permission_step(Permission::parse("provisional"), &mut asked),
            PermissionStep::Allowed
        );
        assert_eq!(
            permission_step(Permission::parse("notDetermined"), &mut asked),
            PermissionStep::Request
        );
        assert!(!asked, "macOS asks, not the app");
        assert_eq!(
            permission_step(Permission::parse("denied"), &mut asked),
            PermissionStep::AskOnce
        );
        assert_eq!(
            permission_step(Permission::parse("denied"), &mut asked),
            PermissionStep::Refused
        );
        assert_eq!(
            permission_step(Permission::parse("??"), &mut asked),
            PermissionStep::Refused,
            "an answer that can't be read is a refusal"
        );
        let q = settings_question(Some("w1"));
        assert_eq!(q.title, "Bay Needs Notifications Permission");
        assert_eq!(q.confirm_title.as_deref(), Some("Open System Settings"));
        assert_eq!(q.window_id.as_deref(), Some("w1"));
    }

    #[test]
    fn the_notifications_a_page_asked_for_are_taken_down_when_it_closes_them() {
        let (b, tab) = browser(false);
        let mut shown = Shown::default();
        shown.show(&b, &tab, &note("gone", ""));
        shown.show(&b, &tab, &note("kept", ""));
        assert_eq!(shown.close("gone"), vec!["web:gone".to_owned()]);
        assert!(shown.close("gone").is_empty());
        assert!(shown.current("web:kept", "kept"));
    }

    #[test]
    fn a_click_opens_the_page_and_tells_it() {
        let (b, tab) = browser(false);
        let mut shown = Shown::default();
        shown.show(&b, &tab, &note("n1", ""));
        let response = |action: &str| Response {
            id: "web:n1".into(),
            action: action.into(),
            tab_id: Some(tab.clone()),
            data: json!({ "engineId": "n1" }),
            ..Default::default()
        };
        let answer = shown.respond(&b, &response("click"));
        assert_eq!(answer.tab.as_deref(), Some(tab.as_str()));
        assert_eq!(
            answer.window.as_deref(),
            Some(b.tabs[&tab].window_id.as_str())
        );
        assert_eq!(
            answer.tell,
            Some((tab.clone(), "n1".into(), "click".into()))
        );
        assert!(!shown.current("web:n1", "n1"), "answered once");
        // A close only tells the page.
        let answer = shown.respond(&b, &response("close"));
        assert_eq!((answer.tab, answer.window), (None, None));
        assert_eq!(answer.tell.map(|t| t.2), Some("close".into()));
        // A tab that's gone: nothing.
        let mut gone = response("click");
        gone.tab_id = Some("nope".into());
        assert_eq!(shown.respond(&b, &gone), Answer::default());
        // The app's own: its window comes forward on a click.
        let own = Response {
            id: "meeting:x".into(),
            action: "click".into(),
            window_id: Some(b.tabs[&tab].window_id.clone()),
            ..Default::default()
        };
        assert_eq!(
            shown.respond(&b, &own).window.as_deref(),
            Some(b.tabs[&tab].window_id.as_str())
        );
    }

    #[test]
    fn a_meeting_is_notified_once_and_only_in_the_background() {
        let now = 1_000_000_000.;
        let event = CalendarEvent {
            occurrence: "e1@1".into(),
            title: "Standup".into(),
            start: now + 5. * 60_000.,
            url: "https://meet.google.com/abc-defg-hij".into(),
            ..Default::default()
        };
        let mut notes = MeetingNotes::default();
        assert!(
            notes.due(Some(&event), true, "always", now).is_none(),
            "app active"
        );
        assert!(notes.due(Some(&event), false, "inBay", now).is_none());
        let posted = notes.due(Some(&event), false, "always", now).unwrap();
        assert_eq!(posted["id"], "meeting:e1@1");
        assert_eq!(posted["title"], "Standup");
        assert_eq!(posted["body"], "Starts in 5 min · Join with Google Meet");
        assert!(
            notes.due(Some(&event), false, "always", now).is_none(),
            "once"
        );
        let untitled = CalendarEvent {
            occurrence: "e2@1".into(),
            start: now - 3. * 60_000.,
            ..Default::default()
        };
        let posted = notes.due(Some(&untitled), false, "always", now).unwrap();
        assert_eq!(posted["title"], "Untitled event");
        assert!(posted["body"].as_str().unwrap().starts_with("Started "));
    }
}
