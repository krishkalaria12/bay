//! A tab an extension opened (bridge.ts openRequestedTab): chrome.tabs.create's address, or a live tab Chrome made
//! (chrome.windows.create), placed in one of the app's windows.

use bay_state::Browser;
use serde_json::Value;

/// The engine's request (TabsRequest).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabsRequest {
    pub url: String,
    pub profile: String,
    pub window: Option<String>,
    /// False: opened behind.
    pub active: Option<bool>,
    /// A live tab Chrome made, to adopt rather than open the address.
    pub adopt_id: Option<String>,
}

impl TabsRequest {
    pub fn parse(payload: &Value) -> Self {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        Self {
            url: text("url").unwrap_or_default(),
            profile: text("profile").unwrap_or_default(),
            window: text("window"),
            active: payload.get("active").and_then(Value::as_bool),
            adopt_id: text("adoptId"),
        }
    }
}

/// Where the tab goes.
#[derive(Clone, Debug, PartialEq)]
pub enum TabRoute {
    /// Nothing to open.
    None,
    /// A new tab in a window (adopting the live tab in its space, when there is one).
    NewTab {
        window_id: String,
        url: String,
        background: bool,
        adopt_id: Option<String>,
        space_id: Option<String>,
    },
    /// A new window, adopting the live tab in a space of its profile.
    AdoptInWindow {
        url: String,
        adopt_id: String,
        space_id: String,
    },
    /// A new window at the address.
    Window { url: String },
}

/// Where the request's tab opens: its window, else the last focused one of its profile, else the last focused. A
/// live tab keeps its profile's cookies and storage: adopted only in a window showing that profile, else in a new
/// window of it; without one, the address opens afresh.
pub fn route(b: &Browser, request: &TabsRequest) -> TabRoute {
    if request.url.is_empty() {
        return TabRoute::None;
    }
    let of_profile = |id: &str| {
        b.windows
            .get(id)
            .is_some_and(|w| !w.incognito && b.engine_profile(&w.space_id) == request.profile)
    };
    let window_id = request
        .window
        .clone()
        .filter(|w| b.windows.contains_key(w))
        .or_else(|| b.ui.focus_order.iter().find(|w| of_profile(w)).cloned())
        .or_else(|| {
            b.ui.focus_order
                .iter()
                .find(|w| b.windows.contains_key(*w))
                .cloned()
        });
    let background = request.active == Some(false);
    if let Some(adopt_id) = &request.adopt_id {
        let in_window = window_id.clone().filter(|w| of_profile(w));
        let space_id = match &in_window {
            Some(w) => b.windows.get(w).map(|w| w.space_id.clone()),
            None => b
                .space_order
                .iter()
                .find(|s| b.engine_profile(s) == request.profile)
                .cloned(),
        };
        if let Some(space_id) = space_id {
            return match in_window {
                Some(window_id) => TabRoute::NewTab {
                    window_id,
                    url: request.url.clone(),
                    background,
                    adopt_id: Some(adopt_id.clone()),
                    space_id: Some(space_id),
                },
                None => TabRoute::AdoptInWindow {
                    url: request.url.clone(),
                    adopt_id: adopt_id.clone(),
                    space_id,
                },
            };
        }
    }
    match window_id {
        Some(window_id) => TabRoute::NewTab {
            window_id,
            url: request.url.clone(),
            background,
            adopt_id: None,
            space_id: None,
        },
        None => TabRoute::Window {
            url: request.url.clone(),
        },
    }
}
