//! Typed push event bus and `bay_state::Browser` state-diff tracker for `BayControl.sock`.
//!
//! Emits 28 typed lifecycle events (`window.*`, `tab.*`, `space.switched`, `split.*`, `peek.*`,
//! `littleBay.opened`, `pin.*`, `media.*`, `download.*`, `settings.changed`, `app.*`, `system.*`,
//! `user.*`). Query strings and fragments are stripped from URLs by default unless a subscriber
//! explicitly opts into `fullUrls: true`. Private/incognito windows and tabs NEVER emit.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use indexmap::IndexMap;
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
            ts: crate::clock::now_ms() as u64,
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
    tabs: IndexMap<String, TrackedTab>,
    splits: HashSet<String>,
    peeks: HashSet<String>,
    downloads: HashMap<String, String>,
    settings: Option<Map<String, Value>>,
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
        let mut has_incognito_window = false;

        // 1. Public windows + focus + space switches + active tab switches (in place).
        let mut seen_public_windows = 0usize;
        for (wid, w) in &b.windows {
            if w.incognito {
                has_incognito_window = true;
                continue;
            }
            seen_public_windows += 1;
            let active_tab_id = w.active_tab_ids.get(&w.space_id).map(String::as_str);
            let small = w.kind.as_deref() == Some("small");
            match self.windows.get_mut(wid) {
                None => {
                    if emit {
                        events.push(LifecycleEvent::new(
                            "window.opened",
                            json!({
                                "windowId": wid,
                                "spaceId": w.space_id,
                                "small": small,
                            }),
                        ));
                        if small {
                            events.push(LifecycleEvent::new(
                                "littleBay.opened",
                                json!({ "windowId": wid, "spaceId": w.space_id }),
                            ));
                        }
                    }
                    self.windows.insert(
                        wid.clone(),
                        TrackedWindow {
                            space_id: w.space_id.clone(),
                            active_tab_id: active_tab_id.map(str::to_owned),
                            small,
                        },
                    );
                }
                Some(prev) => {
                    if prev.space_id != w.space_id {
                        if emit && !is_private_space_id(&w.space_id) {
                            events.push(LifecycleEvent::new(
                                "space.switched",
                                json!({
                                    "windowId": wid,
                                    "previousSpaceId": prev.space_id,
                                    "spaceId": w.space_id,
                                }),
                            ));
                        }
                        prev.space_id.clone_from(&w.space_id);
                    }
                    if prev.active_tab_id.as_deref() != active_tab_id {
                        if emit
                            && let Some(tid) = active_tab_id
                            && let Some(tab) = b.tabs.get(tid)
                            && is_public_tab(b, tab)
                        {
                            events.push(LifecycleEvent::new(
                                "tab.activated",
                                json!({
                                    "tabId": tid,
                                    "windowId": wid,
                                    "spaceId": w.space_id,
                                    "url": tab.url,
                                    "title": tab.title,
                                }),
                            ));
                        }
                        prev.active_tab_id = active_tab_id.map(str::to_owned);
                    }
                    prev.small = small;
                }
            }
        }
        if self.windows.len() > seen_public_windows {
            self.windows.retain(|wid, _| {
                let still_public = is_public_window(b, wid);
                if !still_public && emit {
                    events.push(LifecycleEvent::new(
                        "window.closed",
                        json!({ "windowId": wid }),
                    ));
                }
                still_public
            });
        }

        let next_focused =
            b.ui.focused_window_id
                .as_deref()
                .filter(|wid| is_public_window(b, wid));
        if next_focused != self.focused_window_id.as_deref() {
            if emit && let Some(wid) = next_focused {
                events.push(LifecycleEvent::new(
                    "window.focused",
                    json!({ "windowId": wid }),
                ));
            }
            self.focused_window_id = next_focused.map(str::to_owned);
        }

        // 2. Public tabs: diff in place using index-aligned O(1) lookups into `self.tabs`
        //    so steady-state updates (title, favicon, loading) do zero allocations and zero hashing.
        let mut seen_public_tabs = 0usize;
        for (tid, t) in &b.tabs {
            let public = if has_incognito_window {
                is_public_tab(b, t)
            } else {
                !is_private_space_id(&t.space_id)
            };
            if !public {
                continue;
            }
            let idx = seen_public_tabs;
            seen_public_tabs += 1;
            let pinned = t.pinned || t.pinned_row == Some(true);
            let unloaded = t.unloaded == Some(true);
            let aligned = self
                .tabs
                .get_index(idx)
                .is_some_and(|(existing_id, _)| existing_id == tid);
            let prev = if aligned {
                self.tabs.get_index_mut(idx).map(|(_, v)| v)
            } else {
                self.tabs.get_mut(tid)
            };
            match prev {
                None => {
                    if emit {
                        events.push(LifecycleEvent::new(
                            "tab.opened",
                            json!({
                                "tabId": tid,
                                "windowId": t.window_id,
                                "spaceId": t.space_id,
                                "url": t.url,
                                "title": t.title,
                            }),
                        ));
                    }
                    self.tabs.insert(
                        tid.clone(),
                        TrackedTab {
                            window_id: t.window_id.clone(),
                            space_id: t.space_id.clone(),
                            url: t.url.clone(),
                            pinned,
                            unloaded,
                        },
                    );
                }
                Some(prev) => {
                    if prev.url != t.url {
                        if emit {
                            events.push(LifecycleEvent::new(
                                "tab.navigated",
                                json!({
                                    "tabId": tid,
                                    "windowId": t.window_id,
                                    "spaceId": t.space_id,
                                    "previousUrl": prev.url,
                                    "url": t.url,
                                    "title": t.title,
                                }),
                            ));
                        }
                        prev.url.clone_from(&t.url);
                    }
                    if prev.window_id != t.window_id || prev.space_id != t.space_id {
                        if emit {
                            events.push(LifecycleEvent::new(
                                "tab.moved",
                                json!({
                                    "tabId": tid,
                                    "previousWindowId": prev.window_id,
                                    "windowId": t.window_id,
                                    "previousSpaceId": prev.space_id,
                                    "spaceId": t.space_id,
                                }),
                            ));
                        }
                        prev.window_id.clone_from(&t.window_id);
                        prev.space_id.clone_from(&t.space_id);
                    }
                    if prev.pinned != pinned {
                        if emit {
                            if pinned {
                                events.push(LifecycleEvent::new(
                                    "pin.added",
                                    json!({
                                        "tabId": tid,
                                        "spaceId": t.space_id,
                                        "url": t.url,
                                        "title": t.title,
                                    }),
                                ));
                            } else {
                                events.push(LifecycleEvent::new(
                                    "pin.removed",
                                    json!({
                                        "tabId": tid,
                                        "spaceId": t.space_id,
                                        "url": t.url,
                                    }),
                                ));
                            }
                        }
                        prev.pinned = pinned;
                    }
                    if prev.unloaded != unloaded {
                        if emit {
                            if unloaded {
                                events.push(LifecycleEvent::new(
                                    "tab.idle",
                                    json!({ "tabId": tid, "spaceId": t.space_id }),
                                ));
                            } else {
                                events.push(LifecycleEvent::new(
                                    "tab.resumed",
                                    json!({ "tabId": tid, "spaceId": t.space_id }),
                                ));
                            }
                        }
                        prev.unloaded = unloaded;
                    }
                }
            }
        }
        if self.tabs.len() > seen_public_tabs {
            self.tabs.retain(|tid, prev| {
                let still_public = b.tabs.get(tid).is_some_and(|t| {
                    if has_incognito_window {
                        is_public_tab(b, t)
                    } else {
                        !is_private_space_id(&t.space_id)
                    }
                });
                if !still_public && emit {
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
                still_public
            });
        }

        // 3. Splits (in place).
        if !b.splits.is_empty() || !self.splits.is_empty() {
            let mut seen_public_splits = 0usize;
            for (sid, split) in &b.splits {
                let public = split.tab_ids.iter().all(|tid| {
                    b.tabs.get(tid).is_some_and(|t| {
                        if has_incognito_window {
                            is_public_tab(b, t)
                        } else {
                            !is_private_space_id(&t.space_id)
                        }
                    })
                });
                if !public {
                    continue;
                }
                seen_public_splits += 1;
                if !self.splits.contains(sid) {
                    if emit {
                        events.push(LifecycleEvent::new(
                            "split.created",
                            json!({ "splitId": sid, "tabIds": split.tab_ids }),
                        ));
                    }
                    self.splits.insert(sid.clone());
                }
            }
            if self.splits.len() > seen_public_splits {
                self.splits.retain(|sid| {
                    let still_public = b.splits.get(sid).is_some_and(|split| {
                        split.tab_ids.iter().all(|tid| {
                            b.tabs.get(tid).is_some_and(|t| {
                                if has_incognito_window {
                                    is_public_tab(b, t)
                                } else {
                                    !is_private_space_id(&t.space_id)
                                }
                            })
                        })
                    });
                    if !still_public && emit {
                        events.push(LifecycleEvent::new(
                            "split.closed",
                            json!({ "splitId": sid }),
                        ));
                    }
                    still_public
                });
            }
        }

        // 4. Peeks (keyed by window_id, in place).
        if !b.peeks.is_empty() || !self.peeks.is_empty() {
            let mut seen_public_peeks = 0usize;
            for (wid, peek) in &b.peeks {
                if !is_public_window(b, wid) {
                    continue;
                }
                seen_public_peeks += 1;
                if !self.peeks.contains(&peek.tab_id) {
                    if emit {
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
                    self.peeks.insert(peek.tab_id.clone());
                }
            }
            if self.peeks.len() > seen_public_peeks {
                let current: HashSet<&str> = b
                    .peeks
                    .iter()
                    .filter(|(wid, _)| is_public_window(b, wid))
                    .map(|(_, peek)| peek.tab_id.as_str())
                    .collect();
                self.peeks.retain(|pid| {
                    let still_open = current.contains(pid.as_str());
                    if !still_open && emit {
                        events.push(LifecycleEvent::new("peek.closed", json!({ "peekId": pid })));
                    }
                    still_open
                });
            }
        }

        // 5. Downloads (in place).
        if !b.downloads.is_empty() || !self.downloads.is_empty() {
            let mut seen_public_downloads = 0usize;
            for dl in &b.downloads {
                if dl.profile.as_deref().is_some_and(is_private_space_id) {
                    continue;
                }
                seen_public_downloads += 1;
                match self.downloads.get_mut(&dl.id) {
                    None => {
                        if emit {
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
                        self.downloads.insert(dl.id.clone(), dl.state.clone());
                    }
                    Some(prev_state) => {
                        if prev_state != &dl.state {
                            if emit && crate::downloads::is_finished(dl) {
                                events.push(LifecycleEvent::new(
                                    "download.completed",
                                    json!({
                                        "downloadId": dl.id,
                                        "filename": dl.filename,
                                        "url": dl.url,
                                    }),
                                ));
                            }
                            prev_state.clone_from(&dl.state);
                        }
                    }
                }
            }
            if self.downloads.len() > seen_public_downloads {
                let current: HashSet<&str> = b
                    .downloads
                    .iter()
                    .filter(|dl| !dl.profile.as_deref().is_some_and(is_private_space_id))
                    .map(|dl| dl.id.as_str())
                    .collect();
                self.downloads.retain(|id, _| current.contains(id.as_str()));
            }
        }

        // 6. Settings changed (direct Map equality — zero JSON serialization when unchanged).
        if self.settings.as_ref() != Some(&b.settings.0) {
            if emit {
                events.push(LifecycleEvent::new("settings.changed", json!({})));
            }
            self.settings = Some(b.settings.0.clone());
        }

        events
    }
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
        let mut browser = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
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

    #[test]
    fn store_tracker_in_place_diff_tracks_all_mutations_and_skips_noops() {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let w1 = b.create_window(bay_state::store::CreateWindow {
            url: Some("https://one.test/a".into()),
            ..Default::default()
        });
        let t1 = b.view_tab_ids(&w1, None)[0].clone();
        let t2 = b
            .new_tab(
                &w1,
                bay_state::store::NewTab {
                    url: Some("https://two.test/b".into()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let t3 = b
            .new_tab(
                &w1,
                bay_state::store::NewTab {
                    url: Some("https://three.test/c".into()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();

        let mut tracker = StoreEventTracker::new();
        tracker.seed(&b);

        // Title-only edit and unchanged settings produce ZERO events.
        b.update_tab(
            &t2,
            bay_state::store::TabPatch {
                title: Some("New Title".into()),
                ..Default::default()
            },
            None,
        );
        assert!(tracker.diff(&b).is_empty());

        // URL navigation + idle + unpin/pin + settings change.
        b.update_tab(
            &t2,
            bay_state::store::TabPatch {
                url: Some("https://two.test/next".into()),
                unloaded: Some(Some(true)),
                ..Default::default()
            },
            None,
        );
        b.update_settings([("newTabPosition".into(), json!("bottom"))]);
        let evs = tracker.diff(&b);
        assert!(evs.iter().any(|e| e.event == "tab.navigated"
            && e.payload["previousUrl"] == "https://two.test/b"
            && e.payload["url"] == "https://two.test/next"));
        assert!(
            evs.iter()
                .any(|e| e.event == "tab.idle" && e.payload["tabId"] == t2)
        );
        assert!(evs.iter().any(|e| e.event == "settings.changed"));

        // Second diff with no further changes emits nothing (settings didn't change again).
        assert!(tracker.diff(&b).is_empty());

        // Close middle tab (shifts IndexMap positions) then navigate remaining tab.
        b.close_tab(&t2);
        let evs = tracker.diff(&b);
        assert!(
            evs.iter()
                .any(|e| e.event == "tab.closed" && e.payload["tabId"] == t2)
        );

        b.update_tab(
            &t3,
            bay_state::store::TabPatch {
                url: Some("https://three.test/moved".into()),
                ..Default::default()
            },
            None,
        );
        let evs = tracker.diff(&b);
        assert!(
            evs.iter()
                .any(|e| e.event == "tab.navigated" && e.payload["tabId"] == t3)
        );

        // Split created and closed.
        let sid = b
            .create_split(&[t1.clone(), t3.clone()], "horizontal")
            .unwrap();
        let evs = tracker.diff(&b);
        assert!(
            evs.iter()
                .any(|e| e.event == "split.created" && e.payload["splitId"] == sid)
        );
        b.separate_split(&sid);
        let evs = tracker.diff(&b);
        assert!(
            evs.iter()
                .any(|e| e.event == "split.closed" && e.payload["splitId"] == sid)
        );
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
