//! Validation shared by the desktop adapter and its headless integration tests.
use crate::plugin_browser;
use bay_plugins::protocol::web_address;
use bay_state::Browser;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

pub const STALE: &str = "The selected public web page is no longer available";
const INVALID: &str = "Invalid page.control request";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub window: String,
    pub profile: String,
    pub tab: String,
    pub url: String,
    pub document: (u64, u64),
}

impl Target {
    pub fn resolve(b: &Browser, tab: &str, document: (u64, u64)) -> Option<Self> {
        let (window, profile) = plugin_browser::scope(b).ok()?;
        let t = b.tabs.get(tab)?;
        if !plugin_browser::tab_in_scope(b, tab)
            || b.active_tab_id_ref(&window, None) != Some(tab)
            || b.shown_peek(&window).is_some()
            || b.live.get(tab).is_some_and(|l| l.is_loading)
            || t.is_unloaded()
            || t.engine.as_deref() == Some("webkit")
            || !web_address(&t.url)
            || t.url.len() > 8192
        {
            return None;
        }
        Some(Self {
            window,
            profile,
            tab: tab.to_owned(),
            url: t.url.clone(),
            document,
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Action<'a> {
    Attach,
    Detach,
    Snapshot,
    Screenshot,
    Scroll(i64),
    Click(&'a str),
}

pub struct Request<'a> {
    pub action: Action<'a>,
    pub tab: &'a str,
    pub session: Option<&'a str>,
}

impl<'a> Request<'a> {
    pub fn parse(args: &'a Value) -> Result<Self, &'static str> {
        let fields = args.as_object().ok_or(INVALID)?;
        let string = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0'))
                .ok_or(INVALID)
        };
        let tab = string("tabId")?;
        let action = match string("action")? {
            "attach" => Action::Attach,
            "detach" => Action::Detach,
            "snapshot" => Action::Snapshot,
            "screenshot" => Action::Screenshot,
            "scroll" => Action::Scroll(
                args["deltaY"]
                    .as_i64()
                    .filter(|y| (-4096..=4096).contains(y))
                    .ok_or(INVALID)?,
            ),
            "click" => Action::Click(string("selector")?),
            _ => return Err(INVALID),
        };
        // Count only after checking every required key, so frame IDs, expressions
        // and method overrides are refused even on an otherwise valid request.
        let count = match action {
            Action::Attach => 2,
            Action::Scroll(_) | Action::Click(_) => 4,
            _ => 3,
        };
        if fields.len() != count {
            return Err(INVALID);
        }
        let session = if action == Action::Attach {
            None
        } else {
            Some(string("session")?)
        };
        Ok(Self {
            action,
            tab,
            session,
        })
    }
}

#[derive(Clone)]
pub struct Session {
    id: String,
    generation: u64,
    pub target: Target,
    pub time_origin: f64,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<String, Session>> = RefCell::default();
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

pub fn attached(plugin: &str) -> bool {
    SESSIONS.with_borrow(|sessions| sessions.contains_key(plugin))
}

pub fn retain(current: impl Fn(&Target) -> bool) {
    SESSIONS.with_borrow_mut(|sessions| sessions.retain(|_, s| current(&s.target)));
}

pub fn stop(plugin: &str) {
    SESSIONS.with_borrow_mut(|sessions| sessions.remove(plugin));
}

pub fn session(plugin: &str, generation: u64, req: &Request<'_>) -> Result<Session, String> {
    SESSIONS.with_borrow(|sessions| {
        sessions
            .get(plugin)
            .filter(|s| {
                s.generation == generation
                    && Some(s.id.as_str()) == req.session
                    && s.target.tab == req.tab
            })
            .cloned()
            .ok_or_else(|| STALE.into())
    })
}

pub fn attach(plugin: &str, generation: u64, target: Target, time_origin: f64) -> String {
    let id = NEXT.with(|n| {
        n.set(n.get().wrapping_add(1));
        format!("{generation}-{}", n.get())
    });
    let attachment = Session {
        id: id.clone(),
        generation,
        target,
        time_origin,
    };
    SESSIONS.with_borrow_mut(|sessions| sessions.insert(plugin.to_owned(), attachment));
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, resolve_typed};
    use serde_json::json;

    #[test]
    fn restricts_actions_and_never_accepts_an_engine_method_or_frame() {
        let args = json!({"action":"click","tabId":"t","session":"s","selector":"#next"});
        let parsed = Request::parse(&args).unwrap();
        assert_eq!(parsed.tab, "t");
        assert_eq!(parsed.session, Some("s"));
        assert_eq!(parsed.action, Action::Click("#next"));
        for bad in [
            json!({"action":"Runtime.evaluate","tabId":"t","session":"s"}),
            json!({"action":"attach","tabId":"t","frameId":"other"}),
            json!({"action":"screenshot","tabId":"t","session":"s","method":"other"}),
            json!({"action":"snapshot","tabId":"t"}),
            json!({"action":"click","tabId":"t","session":"s","selector":"x".repeat(513)}),
            json!({"action":"scroll","tabId":"t","session":"s","deltaY":4097}),
        ] {
            assert!(Request::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn navigation_private_windows_hidden_tabs_and_profile_changes_invalidate_targets() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.test/".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&window, None).unwrap();
        let target = Target::resolve(&b, &tab, (1, 2)).expect(STALE);
        assert_ne!(Target::resolve(&b, &tab, (1, 3)).as_ref(), Some(&target));
        assert_ne!(Target::resolve(&b, &tab, (2, 2)).as_ref(), Some(&target));
        b.tabs.get_mut(&tab).unwrap().url = "bay://settings".into();
        assert!(Target::resolve(&b, &tab, (1, 2)).is_none());
        b.tabs.get_mut(&tab).unwrap().url = target.url.clone();
        let space = b.tabs[&tab].space_id.clone();
        b.spaces.get_mut(&space).unwrap().profile_id = Some("other".into());
        assert_ne!(Target::resolve(&b, &tab, (1, 2)).as_ref(), Some(&target));
        let other = b.create_window(CreateWindow {
            incognito: true,
            url: Some(target.url),
            ..Default::default()
        });
        let private = b.active_tab_id(&other, None).unwrap();
        assert!(Target::resolve(&b, &private, (3, 4)).is_none());
        assert!(Target::resolve(&b, &tab, (1, 2)).is_none());
    }

    #[test]
    fn sessions_are_bound_to_plugin_generation_tab_and_explicit_teardown() {
        let target = Target {
            window: "w".into(),
            profile: "p".into(),
            tab: "t".into(),
            url: "https://example.test/".into(),
            document: (2, 3),
        };
        let id = attach("one", 7, target.clone(), 123.0);
        let mut req = Request {
            action: Action::Snapshot,
            tab: "t",
            session: Some(&id),
        };
        assert_eq!(session("one", 7, &req).unwrap().time_origin, 123.);
        assert!(session("two", 7, &req).is_err());
        assert!(session("one", 8, &req).is_err());
        req.tab = "another";
        assert!(session("one", 7, &req).is_err());
        req.tab = "t";
        assert!(attached("one"));
        retain(|t| t.document == (2, 3));
        assert!(attached("one"));
        retain(|t| t.document == (2, 4));
        assert!(!attached("one"));
        let next = attach("one", 7, target, 124.);
        assert!(session("one", 7, &req).is_err());
        req.session = Some(&next);
        assert!(session("one", 7, &req).is_ok());
        stop("one");
        assert!(session("one", 7, &req).is_err());
    }
}
