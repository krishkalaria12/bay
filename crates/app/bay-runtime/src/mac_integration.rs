//! Handoff and AppleScript's store decisions (lib/appIntegrationService.ts and appMenuIntegration.ts).

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use serde::Deserialize;
use serde_json::{Value, json};

/// The scripting dictionary's commands, decoded at the native boundary.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    NewWindow {
        url: Option<String>,
        incognito: Option<bool>,
        profile_id: Option<String>,
    },
    NewTab {
        window_id: Option<String>,
        url: Option<String>,
        index: Option<usize>,
    },
    SetURL {
        tab_id: String,
        url: String,
    },
    CloseTab {
        tab_id: String,
    },
    CloseWindow {
        window_id: String,
    },
    Reload {
        tab_id: String,
    },
    Back {
        tab_id: String,
    },
    Forward {
        tab_id: String,
    },
    FocusTab {
        tab_id: String,
    },
    SetActiveTabIndex {
        window_id: String,
        index: usize,
    },
    FocusProfile {
        profile_id: String,
    },
    Execute {
        tab_id: String,
        code: String,
    },
}

/// Work that needs a page or a native window in the app.
#[derive(Debug, PartialEq)]
pub enum Action {
    Done(Value),
    Page {
        tab_id: String,
        command: &'static str,
    },
    Execute {
        tab_id: String,
        code: String,
    },
    Focus(String),
}

/// What a script can read, including private windows as in the reference app.
pub fn script_state(b: &Browser) -> Value {
    json!({
        "windows": b.window_order.iter().filter_map(|id| {
            let w = b.windows.get(id)?;
            Some(json!({
                "id": id, "title": b.window_title(id), "profileId": w.space_id,
                "incognito": w.incognito, "activeTabId": b.active_tab_id(id, None),
                "tabs": b.view_tab_ids(id, None).iter().filter_map(|id| b.tabs.get(id)).map(|t| json!({
                    "id": t.id, "title": t.custom_title.as_deref().filter(|s| !s.is_empty()).unwrap_or(&t.title),
                    "url": t.url, "pinned": t.pinned,
                    "loading": b.live.get(&t.id).is_some_and(|l| l.is_loading),
                })).collect::<Vec<_>>(),
            }))
        }).collect::<Vec<_>>(),
        "profiles": b.space_order.iter().filter_map(|id| b.spaces.get(id)).map(|s| json!({ "id": s.id, "name": s.name })).collect::<Vec<_>>(),
    })
}

/// A separate list keeps page titles and addresses from private windows out of the Dock.
pub fn dock_windows(b: &Browser) -> Vec<Value> {
    b.window_order
        .iter()
        .filter_map(|id| {
            let window = b.windows.get(id)?;
            if window.is_small() {
                return None;
            }
            let title = if window.incognito {
                "Incognito Window".to_owned()
            } else {
                b.window_title(id)
            };
            Some(json!({"id": id, "title": title}))
        })
        .collect()
}

/// Only regular windows' HTTP(S) pages may be offered to another device.
pub fn activities(b: &Browser) -> Value {
    Value::Array(b.window_order.iter().filter_map(|id| {
        let w = b.windows.get(id)?;
        let tab = b.active_tab_id(id, None).and_then(|id| b.tabs.get(&id));
        let url = tab.filter(|_| !w.incognito).map(|t| t.url.as_str()).filter(|url| {
            url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
        });
        Some(json!({ "windowId": id, "url": url, "title": tab.map(|t| t.custom_title.as_deref().filter(|s| !s.is_empty()).unwrap_or(&t.title)).unwrap_or("") }))
    }).collect())
}

/// Applies store changes and names any native work left for the app.
pub fn run(b: &mut Browser, command: Command) -> Result<Action, &'static str> {
    use Action::*;
    use Command as C;
    let tab = |b: &Browser, id: &str| {
        b.tabs
            .contains_key(id)
            .then_some(())
            .ok_or("That tab no longer exists.")
    };
    let window = |b: &Browser, id: &str| {
        b.windows
            .contains_key(id)
            .then_some(())
            .ok_or("That window no longer exists.")
    };
    Ok(match command {
        C::NewWindow {
            url,
            incognito,
            profile_id,
        } => {
            let id = b.create_window(CreateWindow {
                url,
                incognito: incognito.unwrap_or(false),
                space_id: profile_id,
                ..Default::default()
            });
            Done(json!({ "windowId": id }))
        }
        C::NewTab {
            window_id,
            url,
            index,
        } => {
            let Some(wid) = b.resolve_window_id(window_id.as_deref()) else {
                let wid = b.create_window(CreateWindow {
                    url,
                    ..Default::default()
                });
                return Ok(Done(
                    json!({ "windowId": wid, "tabId": b.active_tab_id(&wid, None) }),
                ));
            };
            let view = b.view_tab_ids(&wid, None);
            let list = b.list_ids(&b.window_list_key(&b.windows[&wid]));
            let index = index.map(|at| {
                let pinned = view.iter().filter(|id| b.tabs[*id].pinned).count();
                view.get(at.max(pinned))
                    .and_then(|id| list.iter().position(|v| v == id))
                    .unwrap_or(list.len())
            });
            let id = b.new_tab(
                &wid,
                NewTab {
                    url,
                    index,
                    ..Default::default()
                },
            );
            Done(json!({ "windowId": wid, "tabId": id }))
        }
        C::SetURL { tab_id, url } => {
            tab(b, &tab_id)?;
            b.navigate(&tab_id, &url, true);
            Done(json!({}))
        }
        C::CloseTab { tab_id } => {
            tab(b, &tab_id)?;
            b.close_tab(&tab_id);
            Done(json!({}))
        }
        C::CloseWindow { window_id } => {
            window(b, &window_id)?;
            b.close_window(&window_id);
            Done(json!({}))
        }
        C::Reload { tab_id } => {
            tab(b, &tab_id)?;
            Page {
                tab_id,
                command: "reload",
            }
        }
        C::Back { tab_id } => {
            tab(b, &tab_id)?;
            Page {
                tab_id,
                command: "back",
            }
        }
        C::Forward { tab_id } => {
            tab(b, &tab_id)?;
            Page {
                tab_id,
                command: "forward",
            }
        }
        C::FocusTab { tab_id } => {
            tab(b, &tab_id)?;
            b.activate(&tab_id, None);
            let wid = b.tabs[&tab_id].window_id.clone();
            b.set_focused_window(&wid);
            Focus(wid)
        }
        C::SetActiveTabIndex { window_id, index } => {
            window(b, &window_id)?;
            let tabs = b.view_tab_ids(&window_id, None);
            let id = index
                .checked_sub(1)
                .and_then(|i| tabs.get(i))
                .ok_or("There’s no tab at that index.")?;
            b.activate(id, Some(&window_id));
            Done(json!({}))
        }
        C::FocusProfile { profile_id } => {
            if !b.spaces.contains_key(&profile_id) {
                return Err("That space no longer exists.");
            }
            if b.one_window_per_space() {
                b.show_space(&profile_id);
                return Ok(Done(json!({})));
            }
            let wid = b
                .resolve_window_id(None)
                .filter(|id| !b.windows[id].incognito)
                .ok_or("There’s no window to show the space in.")?;
            b.switch_space(&wid, &profile_id);
            Done(json!({}))
        }
        C::Execute { tab_id, code } => {
            tab(b, &tab_id)?;
            Execute { tab_id, code }
        }
    })
}

/// Page evaluation's wrapper: values become strings, and rejected promises become script errors.
pub fn execute_wrapper(code: &str) -> String {
    format!(
        r#"
const text = v => {{ if (v === undefined || v === null) return ""; if (typeof v === "string") return v;
  try {{ const json = JSON.stringify(v); return json === undefined ? String(v) : json; }} catch {{ return String(v); }} }};
let value;
try {{ value = (0, eval)({code}); }} catch (e) {{ post("result", JSON.stringify({{ error: String(e) }})); return; }}
Promise.resolve(value).then(v => post("result", JSON.stringify({{ value: text(v) }})),
  e => post("result", JSON.stringify({{ error: String(e) }})));
"#,
        code = serde_json::to_string(code).unwrap_or_default()
    )
}
