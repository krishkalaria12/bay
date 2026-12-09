//! The dev harness (apps/browser/src/lib/devHarness.ts, for the GPUI app): a test script asks a running app about its
//! store, or runs one of its commands, through two files in the app's data folder, as scripts/lib/instance.mjs does
//! with the React Native app. The script writes `dev-eval.js`: a first line `// <id>`, then a JSON command; the app
//! answers in `dev-eval-result.json` with `{"id", "result"}` or `{"id", "error"}`. The GPUI app runs no JavaScript, so
//! the body is a command, not a script:
//!
//! - `{"get": "session"}`: the session it would save; `{"get": "windows"}`: each window's space, shown tab and list;
//!   `{"get": "ui"}`: each window's peek, Find, command bar and split;
//!   `{"get": "tab", "id"}`; `{"get": "settings"}`; `{"get": "effects"}`: what the store asked of the engine since.
//! - `{"run": "<command>", "args": {…}}`: `createWindow`, `closeWindow`, `newTab`, `closeTab`, `activate`, `navigate`,
//!   `switchSpace`, `createSpace`, `pinTabs`, `cleanUpTabs`, `undo`, `updateSettings`, `createSplit`, `openPanel`,
//!   `closePanel`, `find`, `openPeek`, `toggleSidebar`.

use std::path::{Path, PathBuf};

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use serde_json::{Map, Value, json};

pub const REQUEST: &str = "dev-eval.js";
pub const ANSWER: &str = "dev-eval-result.json";

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("\"{key}\" is missing"))
}

fn optional<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Each window: its space, the tab it shows, and its list's tabs (id, address, title, pinned).
fn windows(b: &Browser) -> Value {
    let windows: Vec<Value> = b
        .window_order
        .iter()
        .filter_map(|id| b.windows.get(id))
        .map(|w| {
            let tabs: Vec<Value> = b
                .view_tab_ids(&w.id, None)
                .iter()
                .map(|t| {
                    let tab = &b.tabs[t];
                    json!({ "id": tab.id, "url": tab.url, "title": tab.title, "pinned": tab.pinned_page(), "unloaded": tab.is_unloaded() })
                })
                .collect();
            json!({
                "id": w.id,
                "spaceId": w.space_id,
                "incognito": w.incognito,
                "shown": b.active_tab_id(&w.id, None),
                "focused": b.ui.focused_window_id.as_deref() == Some(w.id.as_str()),
                "tabs": tabs,
            })
        })
        .collect();
    Value::Array(windows)
}

/// The answer to one command.
pub fn answer(b: &mut Browser, command: &Value) -> Result<Value, String> {
    if let Some(what) = command.get("get").and_then(Value::as_str) {
        return match what {
            "session" => serde_json::to_value(b.to_session()).map_err(|e| e.to_string()),
            "windows" => Ok(windows(b)),
            "settings" => Ok(Value::Object(b.settings.0.clone())),
            "downloads" => serde_json::to_value(&b.downloads).map_err(|e| e.to_string()),
            "tab" => {
                let id = text(command, "id")?;
                serde_json::to_value(b.tabs.get(id).ok_or("no such tab")?)
                    .map_err(|e| e.to_string())
            }
            "effects" => Ok(Value::Array(
                b.take_effects()
                    .iter()
                    .map(|e| json!(format!("{e:?}")))
                    .collect(),
            )),
            // Each window's peek, the one it shows, and its Find and command bar state.
            "ui" => Ok(Value::Object(
                b.windows
                    .keys()
                    .map(|id| {
                        let active = b.active_tab_id(id, None);
                        let find = active.as_ref().and_then(|t| b.find.get(t));
                        let panel = b.window_ui.get(id).map(|ui| ui.panel.clone()).unwrap_or_default();
                        let value = json!({
                            "peek": b.peeks.get(id).map(|p| json!({ "tab": p.tab_id, "from": p.from_id })),
                            "shownPeek": b.shown_peek(id).map(|p| p.tab_id.clone()),
                            "find": find.map(|f| json!({ "open": f.open, "query": f.query, "count": f.count, "active": f.active })),
                            "panel": json!({ "open": panel.open, "mode": panel.mode, "text": panel.initial_text }),
                            "split": active.as_ref().and_then(|t| b.split_of(t)).map(|s| json!({ "tabs": s.tab_ids, "sizes": s.sizes.iter().map(|v| v.0).collect::<Vec<_>>() })),
                        });
                        (id.clone(), value)
                    })
                    .collect(),
            )),
            // The space's bookmark tree (its window's when no space is named), as {title: [...]} and "title=url".
            "bookmarks" => {
                let space = optional(command, "space")
                    .map(str::to_owned)
                    .or_else(|| {
                        let w = b.resolve_window_id(None)?;
                        b.windows.get(&w).map(|w| w.space_id.clone())
                    })
                    .ok_or("no space")?;
                let roots = b.bookmarks.roots.get(&space).ok_or("no bookmarks for the space")?;
                fn walk(b: &Browser, id: &str) -> Value {
                    match b.bookmarks.nodes.get(id) {
                        Some(n @ bay_state::store::BookmarkNode::Folder { title, .. }) => {
                            json!({ title.clone(): n.children().iter().map(|c| walk(b, c)).collect::<Vec<_>>() })
                        }
                        Some(bay_state::store::BookmarkNode::Url { title, url, .. }) => json!(format!("{title}={url}")),
                        None => Value::Null,
                    }
                }
                Ok(json!({ "bar": walk(b, &roots.bar), "other": walk(b, &roots.other), "ready": b.bookmarks_ready.contains(&space) }))
            }
            other => Err(format!("nothing to get called {other}")),
        };
    }
    let run = command
        .get("run")
        .and_then(Value::as_str)
        .ok_or("a command has \"get\" or \"run\"")?;
    let args = command.get("args").cloned().unwrap_or_else(|| json!({}));
    let window = optional(&args, "window")
        .map(str::to_owned)
        .or_else(|| b.resolve_window_id(None));
    match run {
        "createWindow" => Ok(json!(b.create_window(CreateWindow {
            url: optional(&args, "url").map(str::to_owned),
            space_id: optional(&args, "space").map(str::to_owned),
            incognito: flag(&args, "incognito"),
            small: flag(&args, "small"),
            ..Default::default()
        }))),
        "addBookmark" | "addBookmarkFolder" => {
            let space = match optional(&args, "space") {
                Some(space) => space.to_owned(),
                None => window
                    .as_ref()
                    .and_then(|w| b.windows.get(w))
                    .map(|w| w.space_id.clone())
                    .ok_or("no space")?,
            };
            let parent = optional(&args, "parent");
            Ok(json!(if run == "addBookmark" {
                b.add_bookmark(
                    &space,
                    text(&args, "url")?,
                    text(&args, "title")?,
                    None,
                    parent,
                    None,
                )
            } else {
                b.add_bookmark_folder(&space, text(&args, "title")?, parent, None)
            }))
        }
        "closeWindow" => {
            b.close_window(text(&args, "id")?);
            Ok(Value::Null)
        }
        "newTab" => {
            let window = window.ok_or("no window")?;
            let options = NewTab {
                url: optional(&args, "url").map(str::to_owned),
                background: flag(&args, "background"),
                opener_id: optional(&args, "opener").map(str::to_owned),
                ..Default::default()
            };
            Ok(json!(b.new_tab(&window, options)))
        }
        "closeTab" => {
            b.close_tab(text(&args, "id")?);
            Ok(Value::Null)
        }
        "activate" => {
            b.activate(text(&args, "id")?, optional(&args, "window"));
            Ok(Value::Null)
        }
        "navigate" => {
            b.navigate(text(&args, "id")?, text(&args, "url")?, true);
            Ok(Value::Null)
        }
        // The page's own report that it went to an address, as the engine sends it: nothing loads.
        "navigated" => {
            b.navigated(
                text(&args, "id")?,
                text(&args, "url")?,
                optional(&args, "title").unwrap_or_default(),
                Default::default(),
            );
            Ok(Value::Null)
        }
        "switchSpace" => {
            b.switch_space(&window.ok_or("no window")?, text(&args, "space")?);
            Ok(Value::Null)
        }
        "createSpace" => Ok(json!(b.create_space(
            text(&args, "name")?,
            None,
            None,
            None,
            optional(&args, "shareWith")
        ))),
        "pinTabs" => {
            b.pin_tabs(
                &strings(&args, "ids"),
                args.get("pinned").and_then(Value::as_bool).unwrap_or(true),
            );
            Ok(Value::Null)
        }
        "cleanUpTabs" => Ok(json!(b.clean_up_tabs(
            &window.ok_or("no window")?,
            args.get("inactiveForMs").and_then(Value::as_f64),
            None
        ))),
        "undo" => Ok(json!(
            b.undo_sidebar_edit(&window.ok_or("no window")?).is_some()
        )),
        "updateSettings" => {
            let patch = args.as_object().cloned().unwrap_or_else(Map::new);
            b.update_settings(patch);
            Ok(Value::Null)
        }
        "createSplit" => Ok(json!(b.create_split(
            &strings(&args, "tabs"),
            optional(&args, "orientation").unwrap_or("horizontal")
        ))),
        "openPanel" => {
            b.open_panel(
                &window.ok_or("no window")?,
                optional(&args, "text").unwrap_or_default(),
            );
            Ok(Value::Null)
        }
        "closePanel" => {
            b.close_panel(&window.ok_or("no window")?);
            Ok(Value::Null)
        }
        "find" => {
            let query = optional(&args, "query").unwrap_or_default().to_owned();
            let at = b.now() as u64;
            b.set_find(text(&args, "id")?, |find| {
                find.open = !flag(&args, "close");
                find.query = query;
                find.focus_request = Some(at);
            });
            Ok(Value::Null)
        }
        "openPeek" => Ok(json!(
            b.open_peek(
                text(&args, "from")?,
                text(&args, "url")?,
                None,
                args.get("point")
                    .and_then(|point| serde_json::from_value(point.clone()).ok())
            )
        )),
        "toggleSidebar" => {
            b.toggle_sidebar(&window.ok_or("no window")?);
            Ok(Value::Null)
        }
        other => Err(format!("no command called {other}")),
    }
}

/// The harness on a data folder: it answers each new request once.
pub struct Harness {
    dir: PathBuf,
    last: Option<String>,
    /// The request file as last read with nothing new in it (modified, length), and when, so an idle poll is a stat.
    seen: Option<(std::time::SystemTime, u64, std::time::Instant)>,
}

/// How long an unchanged request file goes unread: past it, it's read again (a coarse clock can hide a rewrite).
const RECHECK: std::time::Duration = std::time::Duration::from_secs(1);

fn request_id(source: &str) -> Option<&str> {
    source
        .lines()
        .next()?
        .strip_prefix("//")?
        .split_whitespace()
        .next()
}

impl Harness {
    /// A harness on the folder; a request already there when it starts is old, and isn't answered.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        let last = std::fs::read_to_string(dir.join(REQUEST))
            .ok()
            .and_then(|s| request_id(&s).map(str::to_owned));
        Self {
            dir,
            last,
            seen: None,
        }
    }

    /// Whether a new request waits: a stat while the file is unchanged.
    pub fn waiting(&mut self) -> bool {
        let path = self.dir.join(REQUEST);
        let Ok(meta) = std::fs::metadata(&path) else {
            return false;
        };
        let Ok(modified) = meta.modified() else {
            return true;
        };
        if self.seen.is_some_and(|(at, len, read)| {
            (at, len) == (modified, meta.len()) && read.elapsed() < RECHECK
        }) {
            return false;
        }
        let fresh = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| request_id(&s).map(str::to_owned))
            .is_some_and(|id| self.last.as_deref() != Some(id.as_str()));
        // A file written within a tick of the clock can be rewritten with the same time and length (Windows' clock is
        // coarse), so it's trusted unread only once it's older than that.
        let settled = modified.elapsed().is_ok_and(|age| age >= RECHECK);
        self.seen = (!fresh && settled).then(|| (modified, meta.len(), std::time::Instant::now()));
        fresh
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Answers the request if there's a new one; whether there was.
    pub fn poll(&mut self, b: &mut Browser) -> bool {
        self.poll_with(b, |_| None)
    }

    /// As `poll`, with the app's own commands first: `app` answers a command it knows (`{"app": …}`), else None.
    pub fn poll_with(
        &mut self,
        b: &mut Browser,
        mut app: impl FnMut(&Value) -> Option<Result<Value, String>>,
    ) -> bool {
        let Ok(source) = std::fs::read_to_string(self.dir.join(REQUEST)) else {
            return false;
        };
        let Some(id) = request_id(&source).map(str::to_owned) else {
            return false;
        };
        if self.last.as_deref() == Some(id.as_str()) {
            return false;
        }
        self.last = Some(id.clone());
        let body = source.split_once('\n').map_or("", |(_, rest)| rest);
        let reply = match serde_json::from_str::<Value>(body)
            .map_err(|e| format!("not a JSON command: {e}"))
            .and_then(|c| app(&c).unwrap_or_else(|| answer(b, &c)))
        {
            Ok(result) => json!({ "id": id, "result": result }),
            Err(error) => json!({ "id": id, "error": error }),
        };
        // Written whole, then moved into place, so a script never reads half an answer.
        let temp = self.dir.join(format!(".{ANSWER}.{}", std::process::id()));
        if std::fs::write(&temp, reply.to_string()).is_ok() {
            let _ = std::fs::rename(&temp, self.dir.join(ANSWER));
        }
        true
    }
}
