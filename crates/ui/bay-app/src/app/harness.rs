//! The dev harness inside the app (the `harness` feature, off in shipped builds; `harness_off.rs` stands in for it):
//! test scripts, films and benchmarks ask a scratch profile's app for its state and act on it, through bay-dev's two
//! files in BAY_DATA_DIR. `Shell::tick` polls it.

use std::time::Duration;

use bay_engine::api::Call;
use bay_engine::host::AppEvent;
use gpui::{AppContext, Context};

use super::{Inbound, Shell, host, shell};

pub(super) struct Harness {
    /// Only an app given its data folder (BAY_DATA_DIR) answers.
    files: Option<bay_dev::Harness>,
    /// When it last answered: it's polled quickly for a while after.
    answered_at: Option<std::time::Instant>,
}

impl Harness {
    pub fn from_env() -> Self {
        Self {
            files: std::env::var_os("BAY_DATA_DIR")
                .filter(|dir| !dir.is_empty())
                .map(bay_dev::Harness::new),
            answered_at: None,
        }
    }

    /// Wakes the app when a script writes a request.
    #[cfg(target_os = "macos")]
    pub fn watch(
        &self,
        kick: &futures::channel::mpsc::UnboundedSender<()>,
    ) -> Option<bay_runtime::cli::watch::Watch> {
        let files = self.files.as_ref()?;
        let wake = kick.clone();
        bay_runtime::cli::watch::Watch::file(files.dir().join(bay_dev::REQUEST), move || {
            let _ = wake.unbounded_send(());
        })
    }

    /// How soon to poll again, in ms, while a script is asking or the request file can't be watched.
    pub fn poll_every(&self, watching: bool) -> Option<f64> {
        self.files.as_ref()?;
        match self.answered_at {
            Some(at) if at.elapsed() < Duration::from_secs(5) => Some(50.),
            _ => (!watching).then_some(250.),
        }
    }

    /// An event (none: a sync) reached the shell, with a peek open or not.
    pub fn saw(&self, event: Option<&Inbound>, peek: bool) {
        crate::overlay_probe::native_event(event, peek);
    }
}

impl Shell {
    /// Answers a waiting request, then does what it asked; whether the store changed.
    pub(super) fn poll_harness(&mut self, cx: &mut Context<Self>) -> bool {
        let mut benchmark_sleep = None;
        let mut changed = false;
        let mut keys: Vec<String> = Vec::new();
        let mut hover: Option<String> = None;
        let mut swipe: Option<(f64, f64, String)> = None;
        let mut mouse: Option<String> = None;
        let mut native_keys: Option<String> = None;
        let mut mouse_window = None;
        let mut keys_in_settings = false;
        let mut edit_bookmark: Option<(Option<String>, bool)> = None;
        let mut screens: Option<(bool, serde_json::Value)> = None;
        let mut capture_dev: Option<serde_json::Value> = None;
        let mut prompts_dev: Option<serde_json::Value> = None;
        let mut live: Option<serde_json::Value> = None;
        let mut extensions: Option<serde_json::Value> = None;
        let mut media: Option<serde_json::Value> = None;
        let queue = self.queue();
        let media_state = &self.media;
        let page_facts = &self.pages;
        let waiting = self
            .harness
            .files
            .as_mut()
            .is_some_and(bay_dev::Harness::waiting);
        let space_panel = if waiting {
            crate::space_panel_host::describe(self, cx)
        } else {
            serde_json::Value::Null
        };
        let live_windows = &self.open;
        let preview_pages = &self.live;
        if waiting && let Some(files) = &mut self.harness.files {
            let _control = crate::diagnostics::span("control");
            self.harness.answered_at = Some(std::time::Instant::now());
            // The app's own: `{"app": "keys", "keys": ["w", "down", "cmd-enter"]}` types into the focused window, through
            // its key bindings and text fields, as the keyboard does (and never into another app).
            changed = files.poll_with(&mut self.store, |command| {
                match command.get("app").and_then(|v| v.as_str())? {
                    "benchmarkTab" => {
                        let tab = command["tab"].as_str()?;
                        if command["sleep"] == true {
                            benchmark_sleep = Some(tab.to_owned());
                        }
                        Some(Ok(serde_json::json!({"awake":preview_pages.contains_key(tab) && !self.lifecycle.discarded.contains(tab)})))
                    }
                    "a11y" => Some(Ok(crate::platform::a11y::dev(command, cx))),
                    #[cfg(debug_assertions)]
                    "glass" => Some(Ok(crate::overlay_probe::glass(command, cx))),
                    #[cfg(debug_assertions)]
                    "gallery" => Some(Ok(crate::gallery_pictures::dev(command, cx))),
                    "changes" => {
                        let shell = cx.entity();
                        Some(Ok(crate::change_probe::dev(&shell, command, cx)))
                    }
                    "overlays" => {
                        let shell = cx.entity();
                        Some(Ok(crate::overlay_probe::dev(&shell, command, cx)))
                    }
                    "newMenu" => {
                        let shell = cx.entity();
                        Some(Ok(crate::sidebar::new_menu::dev(&shell, command, cx)))
                    }
                    "keys" => {
                        keys_in_settings =
                            command.get("window").and_then(|v| v.as_str()) == Some("settings");
                        keys = command
                            .get("keys")
                            .and_then(|k| k.as_array())
                            .map(|k| {
                                k.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(Ok(serde_json::json!(keys.len())))
                    }
                    // Links from another app, as the Mac hands them over: `{"app": "openUrls", "urls": […],
                    // "sourceApp": bundle id}`.
                    "openUrls" => {
                        let urls = command
                            .get("urls")
                            .and_then(|v| v.as_array())
                            .map(|u| {
                                u.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let source_app = command
                            .get("sourceApp")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        Some(
                            queue
                                .unbounded_send(Inbound::App(AppEvent::OpenUrls {
                                    urls,
                                    source_app,
                                }))
                                .map(|_| serde_json::Value::Null)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    // A menu item chosen, as a click on it is; `"window": id` runs it with that window in front.
                    "menu" => {
                        let id = command
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned();
                        let inbound = match command.get("window").and_then(|v| v.as_str()) {
                            Some(window) => Inbound::MenuIn(window.to_owned(), id),
                            None => Inbound::Menu(id),
                        };
                        Some(
                            queue
                                .unbounded_send(inbound)
                                .map(|_| serde_json::Value::Null)
                                .map_err(|e| e.to_string()),
                        )
                    }
                    // A two-finger swipe replayed in the focused window: `{"app": "swipe", "x": 600, "y": 400,
                    // "steps": [{"phase": "began", "dx": 0}, …]}` (points from its content's top-left).
                    "swipe" => {
                        let at = |k: &str| command.get(k).and_then(|v| v.as_f64()).unwrap_or(400.);
                        swipe = Some((
                            at("x"),
                            at("y"),
                            command
                                .get("steps")
                                .map(|s| s.to_string())
                                .unwrap_or_default(),
                        ));
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Mouse events sent to the focused window alone: `{"app": "mouse", "steps": [{"type": "down",
                    // "x": 100, "y": 200}, …]}` (points from its content's top-left).
                    // Key presses as the Mac's keyboard sends them, through its menus and native views too (unlike
                    // "keys", which goes straight to GPUI): `{"app": "nativeKeys", "keys": ["cmd-k", "escape"]}` sends
                    // them to the focused window; without keys, what took each of the last ones.
                    "nativeKeys" => {
                        let presses: Vec<serde_json::Value> = command
                            .get("keys")
                            .and_then(|k| k.as_array())
                            .map(|k| k.iter().filter_map(|v| v.as_str()).map(native_press).collect())
                            .unwrap_or_default();
                        if command["menu"] == true {
                            let keys = shell::menu_keys();
                            return Some(Ok(serde_json::from_str(&keys).unwrap_or_default()));
                        }
                        if presses.is_empty() {
                            let taken = shell::simulated_keys();
                            return Some(Ok(serde_json::from_str(&taken).unwrap_or_default()));
                        }
                        native_keys = Some(serde_json::Value::Array(presses).to_string());
                        Some(Ok(serde_json::Value::Null))
                    }
                    "mouse" => {
                        mouse_window = command["window"].as_str().map(str::to_owned);
                        if mouse_window.as_deref() == Some("settings") {
                            let Some(handle) = crate::settings::window(cx) else {
                                return Some(Err("Settings is not open".into()));
                            };
                            if let Some(steps) = command.get("steps").map(|s| s.to_string()) {
                                cx.defer(move |cx| {
                                    let _ = cx.update_window(handle.into(), |_, window, _| {
                                        host::simulate_mouse(window, &steps);
                                    });
                                });
                            }
                        } else if mouse_window.as_ref().is_some_and(|id| !live_windows.contains_key(id)) {
                            return Some(Err("Window is not open".into()));
                        } else {
                            mouse = command.get("steps").map(|s| s.to_string());
                        }
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Capture's sessions and toasts: `{"app": "capture"}`; with `"dev": {…}` a step of capture's first
                    // (capture::dev), run once this poll is done.
                    "boosts" => {
                        let shell = cx.entity();
                        let args = command.clone();
                        cx.defer(move |cx| {
                            crate::boosts::dev(&crate::library_host::host(&shell), &args, cx);
                        });
                        Some(Ok(crate::boosts::describe(cx)))
                    }
                    "newTab" => {
                        let window = command["window"].as_str().unwrap_or("w1").to_owned();
                        let args = command.clone();
                        cx.defer(move |cx| crate::new_tab::dev(&window, &args, cx));
                        Some(Ok(crate::new_tab::describe(cx)))
                    }
                    "capture" => {
                        capture_dev = command.get("dev").cloned();
                        Some(Ok(crate::capture::describe(cx)))
                    }
                    // The page's prompts and the app's dialogs: `{"app": "prompts"}`; with `"dev": {…}` a step first
                    // (prompts::dev), run once this poll is done.
                    "prompts" => {
                        prompts_dev = command.get("dev").cloned();
                        Some(Ok(crate::prompts::describe(cx)))
                    }
                    // The choice the next context menu takes (a background instance shows none): `{"app": "menuChoice",
                    // "id": …}`. What the menu held is in the log.
                    "menuChoice" => {
                        bay_widgets::set_menu_choice(
                            command
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                        );
                        Some(Ok(serde_json::Value::Null))
                    }
                    // The menu bar as AppKit holds it: titles, commands, states and submenus.
                    "menuBar" => Some(Ok(bay_widgets::describe_menu_bar())),
                    // The bookmark sheet, as Bookmarks' menus open it: `{"app": "editBookmark", "id": …}` edits, without
                    // an id adds (`"folder": true` a folder).
                    "editBookmark" => {
                        edit_bookmark = Some((
                            command
                                .get("id")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned),
                            command
                                .get("folder")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false),
                        ));
                        Some(Ok(serde_json::Value::Null))
                    }
                    // The pointer resting on a sidebar row ("t:<tab>", "f:<folder>", "g:<group>"): its card.
                    "hover" => {
                        hover = command
                            .get("row")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        Some(Ok(serde_json::Value::Null))
                    }
                    // A site preview's answer for a tab, as if its site had answered (primePreview): `{"app":
                    // "previewPrime", "tab": id, "site": "gmail" | "github", "answer": [the fetch script's list]}`.
                    "previewPrime" => {
                        use bay_runtime::site_previews::PreviewSite;
                        let tab = command
                            .get("tab")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let site = match command.get("site").and_then(|v| v.as_str()) {
                            Some("github") => PreviewSite::Github,
                            _ => PreviewSite::Gmail,
                        };
                        let answer = command
                            .get("answer")
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        if let Some(live) = preview_pages.get(tab) {
                            crate::sidebar::site_preview::prime(
                                tab,
                                live.document_stamp(),
                                site,
                                &answer,
                            );
                        }
                        Some(Ok(serde_json::Value::Null))
                    }
                    // An engine call for a test's data: `{"app": "engine", "name": "nn_…", "profile": "", "args": {…}}`;
                    // its answer goes to the log.
                    "engine" => {
                        let name = command.get("name").and_then(|v| v.as_str())?;
                        let profile = command
                            .get("profile")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let args = command
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        let Some(call) = Call::named(name, profile, args) else {
                            return Some(Err(format!("not an engine call: {name}")));
                        };
                        let name = call.name;
                        self.engine.send(
                            call,
                            Box::new(move |answer| eprintln!("bay-dev engine {name}: {answer}")),
                        );
                        Some(Ok(serde_json::Value::Null))
                    }
                    // A native Swift service: `{"app": "swift", "name": "tidyNames.available",
                    // "args": {…}}`; its answer goes to the log.
                    "swift" => {
                        let name = command.get("name").and_then(|v| v.as_str())?;
                        let Some(verb) = host::services::Verb::named(name) else {
                            return Some(Err(format!("no service called {name}")));
                        };
                        let args = command
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        host::services::call(verb, &args, move |answer| {
                            eprintln!("bay-dev swift {}: {answer}", verb.name())
                        });
                        Some(Ok(serde_json::Value::Null))
                    }
                    "reduceMotion" => {
                        if let Some(reduce) = command["on"].as_bool() {cx.set_reduce_motion(reduce);}
                        Some(Ok(serde_json::json!({"reduceMotion":cx.reduce_motion()})))
                    }
                    "spacePanel" => {
                        let request = command.clone();
                        let shell = cx.entity();
                        cx.defer(move |cx| crate::space_panel_host::dev(&request, &shell, cx));
                        Some(Ok(space_panel.clone()))
                    }
                    // Set up Bay and the import window: `{"app": "onboarding" | "import", …}` (onboarding::dev and
                    // import::dev), answering where they are.
                    kind @ ("onboarding" | "import") => {
                        let onboarding = kind == "onboarding";
                        screens = Some((onboarding, command.clone()));
                        Some(Ok(if onboarding {
                            crate::onboarding::describe(cx)
                        } else {
                            crate::import::describe(cx)
                        }))
                    }
                    // What media holds and sent: `{"app": "media"}`; with "event", "chromeUi" or "do", a step of it
                    // (media::dev), run once this poll is done.
                    "media" => {
                        media = Some(command.clone());
                        Some(Ok(media_state.describe()))
                    }
                    // Live folders (crate::live::dev): `{"app": "live", "get": "state"}` reads, `"run": …` acts.
                    "live" => {
                        live = command.get("run").map(|_| command.clone());
                        if command.get("get").and_then(serde_json::Value::as_str) == Some("keyboard") {
                            let windows = live_windows.iter().filter_map(|(id, open)| {
                                let view = open.handle.entity(cx).ok()?;
                                let view = view.read(cx);
                                Some((id.clone(), serde_json::json!({"state": {"selected": view.sidebar.keyboard_row, "iconPicker": view.live_icon.is_some()}})))
                            }).collect::<serde_json::Map<String, serde_json::Value>>();
                            Some(Ok(serde_json::json!(windows)))
                        } else {
                            Some(Ok(crate::live::dev_read(command)))
                        }
                    }
                    // Extensions (crate::extensions::dev): `{"app": "extensions"}` reads, `"do": …` acts.
                    "extensions" => {
                        extensions = command.get("do").map(|_| command.clone());
                        Some(Ok(crate::extensions::describe(cx)))
                    }
                    // Bay's kill switches and plugins: each reads, and `"do": …` acts.
                    "switches" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::kill_switches::dev(&request, cx));
                        Some(Ok(crate::kill_switches::describe()))
                    }
                    "plugins" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::plugins::dev(&request, cx));
                        Some(Ok(crate::plugins::describe()))
                    }
                    "sync" if command["do"] == "menu" => {
                        Some(crate::sync::dev(command, &cx.entity(), cx))
                    }
                    "sync" => {
                        let request = command.clone();
                        let entity = cx.entity();
                        let state = crate::sync::describe();
                        cx.defer(move |cx| {
                            if let Err(error) = crate::sync::dev(&request, &entity, cx) {
                                eprintln!("bay-dev sync: {error}");
                            }
                        });
                        Some(Ok(state))
                    }
                    "updates" => Some(Ok(crate::updates::dev(command, cx))),
                    // The Easel page's commands (easel::dev): `{"app": "easel", "do": …}`.
                    "easel" => Some(Ok(crate::easel::dev(command, cx))),
                    // Sharing's commands (sharing::dev): `{"app": "sharing", "do": …}`.
                    "sharing" => Some(crate::sharing::dev(crate::library_host::host(&cx.entity()), command, cx)),
                    // The Mac's ties (mac::dev): Finder files, notifications, scripts, Handoff, the Dock. It runs once
                    // this poll is done and answers in the log.
                    "mac" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            let answer = crate::desktop::dev(&request, &entity, cx);
                            eprintln!("bay-dev mac: {answer}");
                        });
                        Some(Ok(serde_json::Value::Null))
                    }
                    // Engine choice (page_engines::dev), run once this poll is done: `{"app": "engines", "do": …,
                    // "tab": id}`; it answers with the tab's engine facts as they are now.
                    "engines" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            entity.update(cx, |shell, cx| {
                                crate::page_engines::dev(&request, shell, cx)
                            })
                        });
                        let tab = command
                            .get("tab")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let facts = page_facts.facts(tab);
                        Some(Ok(serde_json::json!({
                            "engineBack": facts.engine_back,
                            "engineOffer": facts.engine_offer,
                            "protectedVideoRefused": facts.protected_video_refused,
                        })))
                    }
                    // A tear-off's private picture and pager state, without system input.
                    "windowParity" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| crate::sidebar::dev::dev(&request, &entity, cx));
                        Some(Ok(crate::sidebar::dev::describe()))
                    }
                    "motion" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            crate::motion::dev(&request, &entity, cx);
                        });
                        Some(Ok(crate::motion::describe()))
                    }
                    "peek" => Some(Ok(crate::peek::describe(cx))),
                    // Site Controls, zoom, previews and selection, deferred until this poll ends.
                    "site" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| {
                            if let Err(error) = crate::site::dev(&request, &entity, cx) {
                                eprintln!("bay-dev site: {error}");
                            }
                        });
                        Some(Ok(crate::site::dev_state(command, cx)))
                    }
                    // The bay command's side (cli::dev): `{"app": "cli"}` reads, `"do": …` acts once this poll is done.
                    "settings" => {
                        let asked = ["setting", "sheet", "search", "reduceMotion", "recordMotion"];
                        if asked.iter().any(|key| command.get(key).is_some()) {
                            let (entity, request) = (cx.entity(), command.clone());
                            cx.defer(move |cx| {
                                let host = crate::settings_host::host(&entity, cx);
                                crate::settings::dev(&request, &host, cx);
                            });
                        }
                        Some(Ok(crate::settings::describe(cx)))
                    }
                    "telemetry" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::telemetry::dev(&request, cx));
                        Some(Ok(crate::telemetry::describe()))
                    }
                    "cli" => {
                        if command.get("do").is_some() {
                            let request = command.clone();
                            cx.defer(move |cx| crate::cli::dev(&request, cx));
                        }
                        Some(Ok(crate::cli::describe(cx)))
                    }
                    // Tidy Tabs, Tidy Downloads and Ask on Page (tidy::dev), run once this poll is done: `{"app": "tidy",
                    // "do": …}`.
                    "ask" => {
                        let request = command.clone();
                        cx.defer(move |cx| {
                            if let Some(shell) = crate::tidy::shell() {
                                crate::ask::dev(&request, &shell, cx);
                            }
                        });
                        Some(Ok(crate::ask::describe()))
                    }
                    "translate" => {
                        let (entity, request) = (cx.entity(), command.clone());
                        cx.defer(move |cx| crate::translate::dev(&request, &crate::translate_host::host(&entity), cx));
                        Some(Ok(crate::translate::describe(
                            command
                                .get("tab")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or_default(),
                        )))
                    }
                    "tidy" => {
                        let request = command.clone();
                        cx.defer(move |cx| crate::tidy::dev(&request, cx));
                        Some(Ok(crate::tidy::describe(cx)))
                    }
                    other => Some(Err(format!("no app command called {other}"))),
                }
            });
        }
        if let Some(tab) = benchmark_sleep
            && self.may_sleep(&tab, false)
        {
            self.put_to_sleep(&tab);
            changed = true;
        }
        if let Some((x, y, steps)) = swipe
            && let Some(open) = self
                .store
                .ui
                .focused_window_id
                .as_ref()
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_swipe(x, y, &steps);
        }
        if let Some(steps) = native_keys
            && let Some(open) = self
                .store
                .ui
                .focused_window_id
                .as_ref()
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_keys(&steps);
        }
        if let Some(steps) = mouse
            && let Some(open) = mouse_window
                .as_ref()
                .or(self.store.ui.focused_window_id.as_ref())
                .and_then(|id| self.open.get(id))
        {
            open.chrome.simulate_mouse(&steps);
        }
        if let Some(dev) = prompts_dev {
            crate::prompts::dev(self, &dev, cx);
        }
        if let Some(dev) = capture_dev {
            crate::capture::dev(self, &dev, crate::capture_host::host(&cx.entity()), cx);
        }
        if let Some(command) = media {
            self.with_media(|media| crate::media::dev(media, &command, cx));
            self.changed(cx);
        }
        if let Some(command) = live {
            cx.defer(move |cx| crate::live::dev(command, &crate::live::host(cx), cx));
        }
        if let Some(command) = extensions {
            cx.defer(move |cx| crate::extensions::dev(command, cx));
        }
        if let Some((onboarding, command)) = screens {
            cx.defer(move |cx| {
                if onboarding {
                    crate::onboarding::dev(command, cx)
                } else {
                    crate::import::dev(command, cx)
                }
            });
        }
        if let Some((id, folder)) = edit_bookmark {
            let window = self.store.resolve_window_id(None);
            let space = window
                .as_ref()
                .map(|w| bay_runtime::bookmarks_page::bookmark_space_id(&self.store, w));
            self.sheets.bookmark = bay_runtime::bookmark_dialog::edit_bookmark(
                &self.store,
                id.as_deref(),
                window.as_deref(),
                space.as_deref(),
                None,
                folder,
            );
        }
        if let Some(row) = hover {
            let target = self
                .store
                .ui
                .focused_window_id
                .clone()
                .and_then(|id| self.open.get(&id))
                .map(|o| o.handle);
            if let Some(handle) = target {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |view, _, cx| view.dev_hover(&row, cx));
                });
            }
        }
        if !keys.is_empty() {
            let target: Option<gpui::AnyWindowHandle> = if keys_in_settings {
                crate::settings::window(cx).map(Into::into)
            } else {
                self.store
                    .ui
                    .focused_window_id
                    .clone()
                    .and_then(|id| self.open.get(&id))
                    .map(|o| o.handle.into())
            };
            if let Some(handle) = target {
                let typed = std::mem::take(&mut keys);
                cx.defer(move |cx| {
                    // Not handle.update: that holds the window's view, which the keys' own handlers update.
                    let _ = cx.update_window(handle, move |_, window, cx| {
                        for key in &typed {
                            let parsed =
                                gpui::Keystroke::parse_with_os(key, gpui::OperatingSystem::Mac)
                                    .ok();
                            if let Some(keystroke) = parsed {
                                window.dispatch_keystroke(keystroke.clone(), cx);
                                window.dispatch_event(
                                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                                    cx,
                                );
                            }
                        }
                    });
                });
            }
        }
        changed
    }
}

/// A GPUI-style key ("cmd-shift-k", "alt-left", "cmd--") as the native key simulator takes it: {key, modifiers}.
fn native_press(spec: &str) -> serde_json::Value {
    let (mods, key) = match spec.strip_suffix("--") {
        Some(rest) => (rest, "-"),
        None => spec.rsplit_once('-').unwrap_or(("", spec)),
    };
    let modifiers: Vec<&str> = mods
        .split('-')
        .filter_map(|m| match m {
            "cmd" => Some("command"),
            "shift" => Some("shift"),
            "alt" | "opt" => Some("option"),
            "ctrl" => Some("control"),
            _ => None,
        })
        .collect();
    serde_json::json!({ "key": key, "modifiers": modifiers })
}
