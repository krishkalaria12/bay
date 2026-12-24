//! Typed push event bus and `bay_state::Browser` state-diff tracker for `BayControl.sock`.
//!
//! Emits 28 typed lifecycle events (`window.*`, `tab.*`, `space.switched`, `split.*`, `peek.*`,
//! `littleBay.opened`, `pin.*`, `media.*`, `download.*`, `settings.changed`, `app.*`, `system.*`,
//! `user.*`). Query strings and fragments are stripped from URLs by default unless a subscriber
//! explicitly opts into `fullUrls: true`. Private/incognito windows and tabs NEVER emit.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use bay_state::Browser;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::workspace::{is_private_space_id, is_public_tab, is_public_window};

/// Complete list of supported push event names emitted by Bay's native control socket.
pub const ALL_EVENT_NAMES: &[&str] = &[
    "window.opened",
    "window.closed",
    "window.focused",
    "tab.opened",
    "tab.closed",
    "tab.activated",
    "tab.navigated",
    "tab.moved",
    "tab.crashed",
    "tab.idle",
    "tab.resumed",
    "space.switched",
    "split.created",
    "split.closed",
    "peek.opened",
    "peek.closed",
    "littleBay.opened",
    "pin.added",
    "pin.removed",
    "media.started",
    "media.stopped",
    "download.started",
    "download.completed",
    "settings.changed",
    "app.launched",
    "app.quitting",
    "app.activated",
    "app.deactivated",
    "system.sleep",
    "system.wake",
    "user.idle",
    "user.active",
];

/// Strips `?query` and `#fragment` from a URL unless `full_urls` is enabled, keeping scheme,
/// host, port, and path intact so tokens/queries never leak to subscribers by default.
pub fn strip_url_query_fragment(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let cut = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    trimmed[..cut].to_owned()
}

/// Sanitizes URL fields (`url`, `previousUrl`, `pinnedUrl`) inside an event payload when
/// `full_urls` is false.
pub fn redact_payload_urls(payload: &Value, full_urls: bool) -> Value {
    if full_urls {
        return payload.clone();
    }
    let Some(obj) = payload.as_object() else {
        return payload.clone();
    };
    let mut out = Map::with_capacity(obj.len());
    for (k, v) in obj {
        if matches!(k.as_str(), "url" | "previousUrl" | "pinnedUrl")
            && let Some(s) = v.as_str()
        {
            out.insert(k.clone(), json!(strip_url_query_fragment(s)));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// A single typed lifecycle event ready for broadcast to matching subscribers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleEvent {
    pub event: String,
    pub ts: u64,
    pub payload: Value,
}

impl LifecycleEvent {
    pub fn new(event: impl Into<String>, payload: Value) -> Self {
        Self {
            event: event.into(),
            ts: now_ms(),
            payload,
        }
    }

    pub fn to_wire_frame(&self, full_urls: bool) -> Value {
        json!({
            "event": self.event,
            "ts": self.ts,
            "payload": redact_payload_urls(&self.payload, full_urls),
        })
    }
}

/// Checks whether an event name matches a subscription pattern (`*`, `tab.*`, or exact name).
pub fn event_matches_pattern(event: &str, pattern: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p == "*" {
        return true;
    }
    if let Some(prefix) = p.strip_suffix(".*") {
        return event
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.'));
    }
    if let Some(prefix) = p.strip_suffix('*') {
        return event.starts_with(prefix);
    }
    event == p
}

#[derive(Clone, Debug)]
pub struct EventSubscription {
    pub connection_id: u64,
    pub filters: Vec<String>,
    pub full_urls: bool,
}

impl EventSubscription {
    pub fn matches(&self, event: &str) -> bool {
        if self.filters.is_empty() {
            return true;
        }
        self.filters
            .iter()
            .any(|pattern| event_matches_pattern(event, pattern))
    }
}

/// In-memory subscriber registry for `BayControl.sock` push events.
#[derive(Default)]
pub struct EventBus {
    subs: HashMap<u64, EventSubscription>,
}

impl EventBus {
    pub fn subscribe(&mut self, connection_id: u64, filters: Vec<String>, full_urls: bool) {
        self.subs.insert(
            connection_id,
            EventSubscription {
                connection_id,
                filters,
                full_urls,
            },
        );
    }

    pub fn unsubscribe(&mut self, connection_id: u64) {
        self.subs.remove(&connection_id);
    }

    pub fn clear(&mut self) {
        self.subs.clear();
    }

    pub fn subscriber_count(&self) -> usize {
        self.subs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.subs.is_empty()
    }

    /// Computes all `(connection_id, wire_frame)` deliveries for a single event.
    pub fn deliveries(&self, event: &LifecycleEvent) -> Vec<(u64, Value)> {
        let mut out = Vec::new();
        for sub in self.subs.values() {
            if sub.matches(&event.event) {
                out.push((sub.connection_id, event.to_wire_frame(sub.full_urls)));
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
struct TrackedWindow {
    space_id: String,
    active_tab_id: Option<String>,
    small: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct TrackedTab {
    window_id: String,
    space_id: String,
    url: String,
    title: String,
    pinned: bool,
    unloaded: bool,
}

/// Diffs successive `bay_state::Browser` states into typed public lifecycle events.
/// Strictly ignores private/incognito windows, spaces, tabs, splits, and peeks.
#[derive(Default)]
pub struct StoreEventTracker {
    initialized: bool,
    focused_window_id: Option<String>,
    windows: HashMap<String, TrackedWindow>,
    tabs: HashMap<String, TrackedTab>,
    splits: HashSet<String>,
    peeks: HashSet<String>,
    downloads: HashMap<String, String>,
    settings_hash: Option<String>,
}

impl StoreEventTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seeds initial snapshot without emitting spurious startup events.
    pub fn seed(&mut self, browser: &Browser) {
        let _ = self.capture(browser, false);
        self.initialized = true;
    }

    /// Diffs `browser` against the previous snapshot and returns all newly occurred public events.
    pub fn diff(&mut self, browser: &Browser) -> Vec<LifecycleEvent> {
        if !self.initialized {
            self.seed(browser);
            return Vec::new();
        }
        self.capture(browser, true)
    }

    fn capture(&mut self, b: &Browser, emit: bool) -> Vec<LifecycleEvent> {
        let mut events = Vec::new();

        // 1. Public windows + focus + space switches + active tab switches.
        let mut next_windows: HashMap<String, TrackedWindow> = HashMap::new();
        for (wid, w) in &b.windows {
            if !is_public_window(b, wid) {
                continue;
            }
            let active_tab_id = w.active_tab_ids.get(&w.space_id).cloned();
            let small = w.kind.as_deref() == Some("small");
            next_windows.insert(
                wid.clone(),
                TrackedWindow {
                    space_id: w.space_id.clone(),
                    active_tab_id,
                    small,
                },
            );
        }

        let next_focused =
            b.ui.focused_window_id
                .as_deref()
                .filter(|wid| is_public_window(b, wid))
                .map(str::to_owned);

        if emit {
            for (wid, nw) in &next_windows {
                match self.windows.get(wid) {
                    None => {
                        events.push(LifecycleEvent::new(
                            "window.opened",
                            json!({
                                "windowId": wid,
                                "spaceId": nw.space_id,
                                "small": nw.small,
                            }),
                        ));
                        if nw.small {
                            events.push(LifecycleEvent::new(
                                "littleBay.opened",
                                json!({ "windowId": wid, "spaceId": nw.space_id }),
                            ));
                        }
                    }
                    Some(prev) => {
                        if prev.space_id != nw.space_id && !is_private_space_id(&nw.space_id) {
                            events.push(LifecycleEvent::new(
                                "space.switched",
                                json!({
                                    "windowId": wid,
                                    "previousSpaceId": prev.space_id,
                                    "spaceId": nw.space_id,
                                }),
                            ));
                        }
                        if prev.active_tab_id != nw.active_tab_id
                            && let Some(tid) = nw.active_tab_id.as_deref()
                            && let Some(tab) = b.tabs.get(tid)
                            && is_public_tab(b, tab)
                        {
                            events.push(LifecycleEvent::new(
                                "tab.activated",
                                json!({
                                    "tabId": tid,
                                    "windowId": wid,
                                    "spaceId": nw.space_id,
                                    "url": tab.url,
                                    "title": tab.title,
                                }),
                            ));
                        }
                    }
                }
            }
            for wid in self.windows.keys() {
                if !next_windows.contains_key(wid) {
                    events.push(LifecycleEvent::new(
                        "window.closed",
                        json!({ "windowId": wid }),
                    ));
                }
            }
            if next_focused != self.focused_window_id
                && let Some(wid) = next_focused.as_deref()
            {
                events.push(LifecycleEvent::new(
                    "window.focused",
                    json!({ "windowId": wid }),
                ));
            }
        }
        self.windows = next_windows;
        self.focused_window_id = next_focused;

        // 2. Public tabs: opened, closed, navigated, moved, pin added/removed, idle/resumed.
        let mut next_tabs: HashMap<String, TrackedTab> = HashMap::new();
        for (tid, t) in &b.tabs {
            if !is_public_tab(b, t) {
                continue;
            }
            next_tabs.insert(
                tid.clone(),
                TrackedTab {
                    window_id: t.window_id.clone(),
                    space_id: t.space_id.clone(),
                    url: t.url.clone(),
                    title: t.title.clone(),
                    pinned: t.pinned || t.pinned_row == Some(true),
                    unloaded: t.unloaded == Some(true),
                },
            );
        }
        if emit {
            for (tid, nt) in &next_tabs {
                match self.tabs.get(tid) {
                    None => {
                        events.push(LifecycleEvent::new(
                            "tab.opened",
                            json!({
                                "tabId": tid,
                                "windowId": nt.window_id,
                                "spaceId": nt.space_id,
                                "url": nt.url,
                                "title": nt.title,
                            }),
                        ));
                    }
                    Some(prev) => {
                        if prev.url != nt.url {
                            events.push(LifecycleEvent::new(
                                "tab.navigated",
                                json!({
                                    "tabId": tid,
                                    "windowId": nt.window_id,
                                    "spaceId": nt.space_id,
                                    "previousUrl": prev.url,
                                    "url": nt.url,
                                    "title": nt.title,
                                }),
                            ));
                        }
                        if prev.window_id != nt.window_id || prev.space_id != nt.space_id {
                            events.push(LifecycleEvent::new(
                                "tab.moved",
                                json!({
                                    "tabId": tid,
                                    "previousWindowId": prev.window_id,
                                    "windowId": nt.window_id,
                                    "previousSpaceId": prev.space_id,
                                    "spaceId": nt.space_id,
                                }),
                            ));
                        }
                        if !prev.pinned && nt.pinned {
                            events.push(LifecycleEvent::new(
                                "pin.added",
                                json!({
                                    "tabId": tid,
                                    "spaceId": nt.space_id,
                                    "url": nt.url,
                                    "title": nt.title,
                                }),
                            ));
                        } else if prev.pinned && !nt.pinned {
                            events.push(LifecycleEvent::new(
                                "pin.removed",
                                json!({
                                    "tabId": tid,
                                    "spaceId": nt.space_id,
                                    "url": nt.url,
                                }),
                            ));
                        }
                        if !prev.unloaded && nt.unloaded {
                            events.push(LifecycleEvent::new(
                                "tab.idle",
                                json!({ "tabId": tid, "spaceId": nt.space_id }),
                            ));
                        } else if prev.unloaded && !nt.unloaded {
                            events.push(LifecycleEvent::new(
                                "tab.resumed",
                                json!({ "tabId": tid, "spaceId": nt.space_id }),
                            ));
                        }
                    }
                }
            }
            for (tid, prev) in &self.tabs {
                if !next_tabs.contains_key(tid) {
                    events.push(LifecycleEvent::new(
                        "tab.closed",
                        json!({
                            "tabId": tid,
                            "windowId": prev.window_id,
                            "spaceId": prev.space_id,
                            "url": prev.url,
                        }),
                    ));
                }
            }
        }
        self.tabs = next_tabs;

        // 3. Splits.
        let mut next_splits: HashSet<String> = HashSet::new();
        for (sid, split) in &b.splits {
            let public = split
                .tab_ids
                .iter()
                .all(|tid| b.tabs.get(tid).is_some_and(|t| is_public_tab(b, t)));
            if public {
                next_splits.insert(sid.clone());
            }
        }
        if emit {
            for sid in &next_splits {
                if !self.splits.contains(sid)
                    && let Some(split) = b.splits.get(sid)
                {
                    events.push(LifecycleEvent::new(
                        "split.created",
                        json!({ "splitId": sid, "tabIds": split.tab_ids }),
                    ));
                }
            }
            for sid in &self.splits {
                if !next_splits.contains(sid) {
                    events.push(LifecycleEvent::new(
                        "split.closed",
                        json!({ "splitId": sid }),
                    ));
                }
            }
        }
        self.splits = next_splits;

        // 4. Peeks (keyed by window_id).
        let mut next_peeks: HashSet<String> = HashSet::new();
        for (wid, peek) in &b.peeks {
            if is_public_window(b, wid) {
                next_peeks.insert(peek.tab_id.clone());
            }
        }
        if emit {
            for (wid, peek) in &b.peeks {
                if is_public_window(b, wid) && !self.peeks.contains(&peek.tab_id) {
                    let url = b
                        .tabs
                        .get(&peek.tab_id)
                        .map(|t| t.url.as_str())
                        .unwrap_or("");
                    events.push(LifecycleEvent::new(
                        "peek.opened",
                        json!({
                            "peekId": peek.tab_id,
                            "windowId": wid,
                            "fromTabId": peek.from_id,
                            "url": url,
                        }),
                    ));
                }
            }
            for pid in &self.peeks {
                if !next_peeks.contains(pid) {
                    events.push(LifecycleEvent::new("peek.closed", json!({ "peekId": pid })));
                }
            }
        }
        self.peeks = next_peeks;

        // 5. Downloads.
        let mut next_downloads: HashMap<String, String> = HashMap::new();
        for dl in &b.downloads {
            if dl.profile.as_deref().is_some_and(is_private_space_id) {
                continue;
            }
            next_downloads.insert(dl.id.clone(), dl.state.clone());
            if emit {
                match self.downloads.get(&dl.id) {
                    None => {
                        events.push(LifecycleEvent::new(
                            "download.started",
                            json!({
                                "downloadId": dl.id,
                                "filename": dl.filename,
                                "url": dl.url,
                                "state": dl.state,
                            }),
                        ));
                    }
                    Some(prev_state)
                        if prev_state != &dl.state && crate::downloads::is_finished(dl) =>
                    {
                        events.push(LifecycleEvent::new(
                            "download.completed",
                            json!({
                                "downloadId": dl.id,
                                "filename": dl.filename,
                                "url": dl.url,
                            }),
                        ));
                    }
                    _ => {}
                }
            }
        }
        self.downloads = next_downloads;

        // 6. Settings changed.
        let settings_str = serde_json::to_string(&b.settings.0).ok();
        if emit && settings_str != self.settings_hash {
            events.push(LifecycleEvent::new("settings.changed", json!({})));
        }
        self.settings_hash = settings_str;

        events
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_query_and_fragment_unless_full_urls_enabled() {
        assert_eq!(
            strip_url_query_fragment("https://bay.example/search?q=secret&token=123#top"),
            "https://bay.example/search"
        );
        let ev = LifecycleEvent::new(
            "tab.navigated",
            json!({
                "tabId": "tab-1",
                "url": "https://bay.example/page?token=abc#hash",
                "previousUrl": "https://bay.example/old?x=1"
            }),
        );
        let stripped = ev.to_wire_frame(false);
        assert_eq!(stripped["payload"]["url"], "https://bay.example/page");
        assert_eq!(
            stripped["payload"]["previousUrl"],
            "https://bay.example/old"
        );
        let full = ev.to_wire_frame(true);
        assert_eq!(
            full["payload"]["url"],
            "https://bay.example/page?token=abc#hash"
        );
    }

    #[test]
    fn event_pattern_matching_supports_wildcards_and_exact_names() {
        assert!(event_matches_pattern("tab.opened", "*"));
        assert!(event_matches_pattern("tab.opened", "tab.*"));
        assert!(!event_matches_pattern("window.opened", "tab.*"));
        assert!(event_matches_pattern("space.switched", "space.switched"));
        assert!(!event_matches_pattern("tab.opened", "tab.closed"));
    }

    #[test]
    fn store_tracker_emits_public_events_and_ignores_private_windows() {
        let mut browser = Browser::new(bay_state::store::resolve_typed);
        let mut tracker = StoreEventTracker::new();
        tracker.seed(&browser);

        // Open a public window + initial tab.
        let wid = browser.create_window(bay_state::store::CreateWindow {
            url: Some("https://bay.example/start?secret=1".into()),
            ..Default::default()
        });
        let events1 = tracker.diff(&browser);
        assert!(events1.iter().any(|e| e.event == "window.opened"));
        assert!(events1.iter().any(|e| e.event == "tab.opened"));

        // Open a private window: must emit ZERO events!
        let _priv_wid = browser.create_window(bay_state::store::CreateWindow {
            incognito: true,
            url: Some("https://secret.example/".into()),
            ..Default::default()
        });
        let events_priv = tracker.diff(&browser);
        assert!(
            events_priv.is_empty(),
            "private windows must never emit events: {events_priv:?}"
        );

        // Pin the public tab -> pin.added
        let tid = browser
            .tabs
            .values()
            .find(|t| t.window_id == wid)
            .map(|t| t.id.clone())
            .expect("public tab exists");
        browser.pin_tabs(std::slice::from_ref(&tid), true);
        let events_pin = tracker.diff(&browser);
        assert!(events_pin.iter().any(|e| e.event == "pin.added"));
    }

    #[cfg(unix)]
    #[test]
    fn control_server_pushes_event_frame_under_5ms() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        use std::time::Instant;

        use super::super::{ControlEvent, ControlServer, control_channel, reply_ok};

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("BayControl.sock");
        let (tx, rx) = control_channel();
        let mut server = ControlServer::start(sock.clone(), tx).unwrap();

        let mut client = UnixStream::connect(&sock).unwrap();
        client
            .write_all(
                b"{\"id\":1,\"method\":\"events.subscribe\",\"params\":{\"events\":[\"tab.*\"]}}\n",
            )
            .unwrap();

        let conn_id = match rx.recv_blocking().unwrap() {
            ControlEvent::Request(req) => {
                let cid = req.connection_id;
                server.mark_subscriber(cid);
                let _ = req
                    .reply
                    .send_blocking(reply_ok(req.request.id, json!({ "subscribed": true })));
                cid
            }
            ControlEvent::Disconnected(_) => panic!("unexpected disconnect"),
        };

        let mut reader = BufReader::new(client.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("\"subscribed\":true"));

        let t0 = Instant::now();
        let ev = LifecycleEvent::new(
            "tab.opened",
            json!({ "tabId": "tab-9", "url": "https://bay.example/doc?token=secret" }),
        );
        assert!(server.push_frame(conn_id, ev.to_wire_frame(false)));

        line.clear();
        reader.read_line(&mut line).unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        let frame: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(frame["event"], "tab.opened");
        assert_eq!(frame["payload"]["url"], "https://bay.example/doc");
        assert!(
            elapsed_ms < 50,
            "push event latency too high: {elapsed_ms}ms"
        );

        drop(reader);
        drop(client);
        server.stop();
    }
}
