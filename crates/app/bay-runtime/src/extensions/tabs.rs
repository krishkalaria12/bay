//! A tab an extension opened (bridge.ts openRequestedTab): chrome.tabs.create's address, or a live tab Chrome made
//! (chrome.windows.create), placed in one of the app's windows.

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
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
        background: bool,
    },
    /// A new window at the address.
    Window { url: String, background: bool },
}

/// The request's window, else the last focused one of its profile that isn't private (addFromWebStore's target).
pub fn window_of_profile(b: &Browser, request: &TabsRequest) -> Option<String> {
    request
        .window
        .clone()
        .filter(|w| b.windows.contains_key(w))
        .or_else(|| {
            b.ui.focus_order
                .iter()
                .find(|id| {
                    b.windows.get(*id).is_some_and(|w| {
                        !w.incognito && b.engine_profile(&w.space_id) == request.profile
                    })
                })
                .cloned()
        })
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
                    background,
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
            background,
        },
    }
}

/// The space a popup's or side panel's link opens in: the window's when it runs in that profile, else the first of
/// that profile's (pageSpaceId).
pub fn page_space_id(b: &Browser, window_id: &str, page_profile: &str) -> String {
    let window_space = b.windows.get(window_id).map(|w| w.space_id.clone());
    if let Some(space) = window_space
        .as_ref()
        .filter(|s| b.engine_profile(s) == page_profile)
    {
        return space.clone();
    }
    b.space_order
        .iter()
        .find(|s| b.engine_profile(s) == page_profile)
        .cloned()
        .or(window_space)
        .unwrap_or_else(|| b.settings.default_space_id().to_owned())
}

/// A link a popup or side panel opened (openFromPage without a tab of its own): a new window for "window" and
/// "incognito", else a tab in its window, behind for "background". "current" has no tab to load in. Whether a popup
/// closes after: anything not opened behind.
pub fn open_from_extension_page(
    b: &mut Browser,
    window_id: &str,
    page_profile: &str,
    request: &crate::pages::OpenRequest,
) -> bool {
    let Some(w) = b.windows.get(window_id).cloned() else {
        return false;
    };
    let space_id = page_space_id(b, window_id, page_profile);
    match request.disposition.as_str() {
        "current" => return false,
        "incognito" => {
            b.create_window(CreateWindow {
                incognito: true,
                url: Some(request.url.clone()),
                adopt_id: request.adopt_id.clone().filter(|a| a.starts_with("tab:")),
                ..Default::default()
            });
        }
        "window" => {
            b.create_window(CreateWindow {
                incognito: w.incognito,
                space_id: (!w.incognito).then_some(space_id),
                url: Some(request.url.clone()),
                adopt_id: request.adopt_id.clone().filter(|_| !w.incognito),
                ..Default::default()
            });
        }
        disposition => {
            b.new_tab(
                window_id,
                NewTab {
                    url: Some(request.url.clone()),
                    adopt_id: request.adopt_id.clone(),
                    space_id: Some(space_id),
                    background: disposition == "background" || w.is_small(),
                    ..Default::default()
                },
            );
        }
    }
    request.disposition != "background"
}

/// A page in a tab of a window with that profile, else a new window of it.
pub fn open_in_profile(b: &mut Browser, request: &TabsRequest) {
    if let Some(window_id) = window_of_profile(b, request) {
        let options = NewTab {
            url: Some(request.url.clone()),
            ..Default::default()
        };
        b.new_tab(&window_id, options);
        return;
    }
    let space_id = b
        .space_order
        .iter()
        .find(|s| b.engine_profile(s) == request.profile)
        .cloned();
    b.create_window(CreateWindow {
        url: Some(request.url.clone()),
        space_id,
        ..Default::default()
    });
}

pub fn open_requested_tab(b: &mut Browser, request: &TabsRequest) {
    match route(b, request) {
        TabRoute::None => {}
        TabRoute::NewTab {
            window_id,
            url,
            background,
            adopt_id,
            space_id,
        } => {
            b.new_tab(
                &window_id,
                NewTab {
                    url: Some(url),
                    background,
                    adopt_id,
                    space_id,
                    ..Default::default()
                },
            );
        }
        TabRoute::AdoptInWindow {
            url,
            adopt_id,
            space_id,
            background,
        } => {
            b.create_window(CreateWindow {
                url: Some(url),
                adopt_id: Some(adopt_id),
                space_id: Some(space_id),
                background,
                ..Default::default()
            });
        }
        TabRoute::Window { url, background } => {
            b.create_window(CreateWindow {
                url: Some(url),
                background,
                ..Default::default()
            });
        }
    }
}
