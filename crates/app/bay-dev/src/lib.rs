//! The dev harness: a test script (scripts/lib/instance.mjs) asks a running app about its store,
//! or runs one of its commands, through `dev-eval.js` and `dev-eval-result.json` in the data folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use bay_state::Browser;
use bay_state::store::{BookmarkNode, CreateWindow, NewTab};
use serde_json::{Map, Value, json};

pub const REQUEST: &str = "dev-eval.js";
pub const ANSWER: &str = "dev-eval-result.json";
const RECHECK: Duration = Duration::from_secs(1);

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("\"{key}\" is missing"))
}
fn opt<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}
fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
fn space_for(b: &Browser, v: &Value, window: Option<&str>) -> Result<String, String> {
    opt(v, "space")
        .map(str::to_owned)
        .or_else(|| {
            let w = window
                .map(str::to_owned)
                .or_else(|| b.resolve_window_id(None))?;
            b.windows.get(&w).map(|w| w.space_id.clone())
        })
        .ok_or_else(|| "no space".into())
}

fn windows(b: &Browser) -> Value {
    Value::Array(
        b.window_order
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
                    "id": w.id, "spaceId": w.space_id, "incognito": w.incognito,
                    "shown": b.active_tab_id(&w.id, None),
                    "focused": b.ui.focused_window_id.as_deref() == Some(w.id.as_str()),
                    "tabs": tabs,
                })
            })
            .collect(),
    )
}

fn walk_bookmarks(b: &Browser, id: &str) -> Value {
    match b.bookmarks.nodes.get(id) {
        Some(n @ BookmarkNode::Folder { title, .. }) => {
            json!({ title.clone(): n.children().iter().map(|c| walk_bookmarks(b, c)).collect::<Vec<_>>() })
        }
        Some(BookmarkNode::Url { title, url, .. }) => json!(format!("{title}={url}")),
        None => Value::Null,
    }
}

/// The answer to one command.
pub fn answer(b: &mut Browser, cmd: &Value) -> Result<Value, String> {
    if let Some(what) = opt(cmd, "get") {
        return match what {
            "session" => serde_json::to_value(b.to_session()).map_err(|e| e.to_string()),
            "windows" => Ok(windows(b)),
            "settings" => Ok(Value::Object(b.settings.0.clone())),
            "downloads" => serde_json::to_value(&b.downloads).map_err(|e| e.to_string()),
            "tab" => serde_json::to_value(b.tabs.get(text(cmd, "id")?).ok_or("no such tab")?)
                .map_err(|e| e.to_string()),
            "effects" => Ok(Value::Array(
                b.take_effects().iter().map(|e| json!(format!("{e:?}"))).collect(),
            )),
            "ui" => Ok(Value::Object(
                b.windows
                    .keys()
                    .map(|id| {
                        let active = b.active_tab_id(id, None);
                        let find = active.as_ref().and_then(|t| b.find.get(t));
                        let panel = b.window_ui.get(id).map(|ui| ui.panel.clone()).unwrap_or_default();
                        let val = json!({
                            "peek": b.peeks.get(id).map(|p| json!({ "tab": p.tab_id, "from": p.from_id })),
                            "shownPeek": b.shown_peek(id).map(|p| p.tab_id.clone()),
                            "find": find.map(|f| json!({ "open": f.open, "query": f.query, "count": f.count, "active": f.active })),
                            "panel": { "open": panel.open, "mode": panel.mode, "text": panel.initial_text },
                            "split": active.as_ref().and_then(|t| b.split_of(t)).map(|s| json!({ "tabs": s.tab_ids, "sizes": s.sizes.iter().map(|v| v.0).collect::<Vec<_>>() })),
                        });
                        (id.clone(), val)
                    })
                    .collect(),
            )),
            "bookmarks" => {
                let space = space_for(b, cmd, None)?;
                let roots = b.bookmarks.roots.get(&space).ok_or("no bookmarks for the space")?;
                Ok(json!({ "bar": walk_bookmarks(b, &roots.bar), "other": walk_bookmarks(b, &roots.other), "ready": b.bookmarks_ready.contains(&space) }))
            }
            other => Err(format!("nothing to get called {other}")),
        };
    }
    let run = opt(cmd, "run").ok_or("a command has \"get\" or \"run\"")?;
    let a = cmd.get("args").cloned().unwrap_or_else(|| json!({}));
    let win = opt(&a, "window")
        .map(str::to_owned)
        .or_else(|| b.resolve_window_id(None));
    let w = || win.as_deref().ok_or_else(|| "no window".to_owned());
    let null = || Ok(Value::Null);
    match run {
        "createWindow" => Ok(json!(b.create_window(CreateWindow {
            url: opt(&a, "url").map(str::to_owned),
            space_id: opt(&a, "space").map(str::to_owned),
            incognito: flag(&a, "incognito"),
            small: flag(&a, "small"),
            ..Default::default()
        }))),
        "addBookmark" => Ok(json!(b.add_bookmark(
            &space_for(b, &a, win.as_deref())?,
            text(&a, "url")?,
            text(&a, "title")?,
            None,
            opt(&a, "parent"),
            None
        ))),
        "addBookmarkFolder" => Ok(json!(b.add_bookmark_folder(
            &space_for(b, &a, win.as_deref())?,
            text(&a, "title")?,
            opt(&a, "parent"),
            None
        ))),
        "closeWindow" => {
            b.close_window(text(&a, "id")?);
            null()
        }
        "newTab" => Ok(json!(b.new_tab(
            w()?,
            NewTab {
                url: opt(&a, "url").map(str::to_owned),
                background: flag(&a, "background"),
                opener_id: opt(&a, "opener").map(str::to_owned),
                ..Default::default()
            }
        ))),
        "closeTab" => {
            b.close_tab(text(&a, "id")?);
            null()
        }
        "activate" => {
            b.activate(text(&a, "id")?, opt(&a, "window"));
            null()
        }
        "navigate" => {
            b.navigate(text(&a, "id")?, text(&a, "url")?, true);
            null()
        }
        "navigated" => {
            b.navigated(
                text(&a, "id")?,
                text(&a, "url")?,
                opt(&a, "title").unwrap_or_default(),
                Default::default(),
            );
            null()
        }
        "switchSpace" => {
            b.switch_space(w()?, text(&a, "space")?);
            null()
        }
        "createSpace" => Ok(json!(b.create_space(
            text(&a, "name")?,
            None,
            None,
            None,
            opt(&a, "shareWith")
        ))),
        "pinTabs" => {
            b.pin_tabs(
                &strings(&a, "ids"),
                a.get("pinned").and_then(Value::as_bool).unwrap_or(true),
            );
            null()
        }
        "cleanUpTabs" => Ok(json!(b.clean_up_tabs(
            w()?,
            a.get("inactiveForMs").and_then(Value::as_f64),
            None
        ))),
        "undo" => Ok(json!(b.undo_sidebar_edit(w()?).is_some())),
        "updateSettings" => {
            b.update_settings(a.as_object().cloned().unwrap_or_else(Map::new));
            null()
        }
        "createSplit" => Ok(json!(b.create_split(
            &strings(&a, "tabs"),
            opt(&a, "orientation").unwrap_or("horizontal")
        ))),
        "openPanel" => {
            b.open_panel(w()?, opt(&a, "text").unwrap_or_default());
            null()
        }
        "closePanel" => {
            b.close_panel(w()?);
            null()
        }
        "find" => {
            let (query, at) = (
                opt(&a, "query").unwrap_or_default().to_owned(),
                b.now() as u64,
            );
            b.set_find(text(&a, "id")?, |f| {
                f.open = !flag(&a, "close");
                f.query = query;
                f.focus_request = Some(at);
            });
            null()
        }
        "openPeek" => Ok(json!(
            b.open_peek(
                text(&a, "from")?,
                text(&a, "url")?,
                None,
                a.get("point")
                    .and_then(|p| serde_json::from_value(p.clone()).ok())
            )
        )),
        "toggleSidebar" => {
            b.toggle_sidebar(w()?);
            null()
        }
        other => Err(format!("no command called {other}")),
    }
}

/// The harness on a data folder: it answers each new request once.
pub struct Harness {
    dir: PathBuf,
    last: Option<String>,
    seen: Option<(SystemTime, u64, Instant)>,
}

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
        let settled = modified.elapsed().is_ok_and(|age| age >= RECHECK);
        self.seen = (!fresh && settled).then(|| (modified, meta.len(), Instant::now()));
        fresh
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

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
        let temp = self.dir.join(format!(".{ANSWER}.{}", std::process::id()));
        if std::fs::write(&temp, reply.to_string()).is_ok() {
            let _ = std::fs::rename(&temp, self.dir.join(ANSWER));
        }
        true
    }
}
