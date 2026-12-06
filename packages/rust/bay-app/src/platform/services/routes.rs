//! The app's service verbs ("area.method", as the Swift services name them) on the Chromium host: the host module,
//! method and positional arguments each verb becomes (engine/chromium/src/chrome/browser/bay/webui/
//! native_contracts.g.h), and the host events each area hears back. Portable, so macOS tests check the table.
//!
//! A verb with no Windows/Linux backend is [`Route::Unsupported`]: its caller gets null, which every caller already
//! treats as failure, and `platform::capabilities` turns the matching controls off.

use serde_json::{Value, json};

#[cfg(test)]
#[path = "../../import/backend.rs"]
mod import_backend;

/// One call to the host's service bus.
#[derive(Clone, Debug, PartialEq)]
pub struct HostCall {
    pub module: &'static str,
    pub method: &'static str,
    /// Positional arguments: always a JSON array.
    pub args: Value,
}

impl HostCall {
    fn new(module: &'static str, method: &'static str, args: Value) -> Self {
        debug_assert!(args.is_array());
        Self {
            module,
            method,
            args,
        }
    }
}

/// What the app's answer is made of once the host has answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The host's answer, unchanged.
    Answer,
    /// A fixed answer once the host succeeded (the host acknowledges with null where Swift answered true).
    Fixed(Value),
    /// The answer of a second call made after the first succeeded (an updater action answers the new state).
    Then(HostCall),
}

/// How a verb is answered away from macOS.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Host {
        call: HostCall,
        reply: Reply,
    },
    /// Shared-folder watching follows a whole set; the transport keeps the previous one (see [`watch_folders`]).
    WatchFolders(Vec<String>),
    /// Import jobs retain native tokens and adapt their asynchronous replies.
    Import,
    /// No Windows/Linux service: null, with the feature's capability off.
    Unsupported,
}

fn host(module: &'static str, method: &'static str, args: Value) -> Route {
    Route::Host {
        call: HostCall::new(module, method, args),
        reply: Reply::Answer,
    }
}

fn text(args: &Value, key: &str) -> Value {
    Value::String(args[key].as_str().unwrap_or_default().to_owned())
}

fn updater_state() -> HostCall {
    HostCall::new("BayApp", "updaterState", json!([]))
}

fn updater_action(args: &Value) -> Route {
    let (method, call_args) = match args["action"].as_str() {
        Some("check") => ("checkForUpdates", json!([])),
        Some("installPending") => ("installPendingUpdate", json!([])),
        Some("automaticChecks") => ("setAutomaticUpdateChecks", json!([args["on"] == true])),
        Some("automaticDownloads") => ("setAutomaticUpdateDownloads", json!([args["on"] == true])),
        Some("channel") => ("setUpdateChannel", json!([text(args, "channel")])),
        _ => return Route::Unsupported,
    };
    Route::Host {
        call: HostCall::new("BayApp", method, call_args),
        reply: Reply::Then(updater_state()),
    }
}

/// The route for `verb` with its Swift-shaped `args` object.
pub fn route(verb: &str, args: &Value) -> Route {
    match verb {
        "import.begin" | "import.list" | "import.chooseFile" | "import.read" | "import.write"
        | "import.unlock" | "import.forget" | "import.extensions" | "import.extension"
        | "import.debug" => Route::Import,
        // Registering a native notification sink still needs extraction from NativeHost.
        "notifications.start" => Route::Unsupported,
        "notifications.permission" => host("BayApp", "notificationPermission", json!([])),
        "notifications.request" => host("BayApp", "requestNotificationPermission", json!([])),
        "notifications.post" => host("BayApp", "postNotification", json!([args])),
        "notifications.remove" => host(
            "BayApp",
            "removeNotifications",
            json!([args["ids"].as_array().cloned().unwrap_or_default()]),
        ),
        "notifications.openSettings" => Route::Host {
            call: HostCall::new("BayApp", "openNotificationSettings", json!([])),
            reply: Reply::Fixed(Value::Bool(true)),
        },

        // The host starts its updater with the browser; both read the shared state.
        "updater.state" | "updater.start" => Route::Host {
            call: updater_state(),
            reply: Reply::Answer,
        },
        "updater.action" => updater_action(args),
        "engine.tabStrips" => host("BayCEF", "tabStrips", json!([])),
        "engine.tabStripCommand" => host(
            "BayCEF",
            "tabStripCommand",
            json!([args["id"], args["command"]]),
        ),
        "profiles.deleteData" => host(
            "BayCEF",
            "deleteProfileData",
            json!([text(args, "profile")]),
        ),

        "localFiles.inspect" | "localFiles.list" | "localFiles.open" => host(
            "BayLocalFiles",
            match verb {
                "localFiles.inspect" => "inspect",
                "localFiles.list" => "list",
                _ => "open",
            },
            json!([text(args, "root"), text(args, "relative")]),
        ),
        "localFiles.reconnect" => host(
            "BayLocalFiles",
            "reconnect",
            json!([text(args, "root"), text(args, "kind")]),
        ),
        "localFiles.drag" => host(
            "BayLocalFiles",
            "startDrag",
            json!([
                text(args, "root"),
                if args["pinned"] == true {
                    text(args, "relative")
                } else {
                    Value::Null
                }
            ]),
        ),
        "localFiles.devDrop" => host(
            "BayLocalFiles",
            "devDrop",
            json!([text(args, "window"), args["paths"].clone()]),
        ),

        "sharing.saveText" => host(
            "BayShell",
            "saveTextFile",
            json!([text(args, "name"), text(args, "text")]),
        ),
        "sharing.openText" => host(
            "BayShell",
            "openTextFile",
            json!([args["extensions"].as_array().cloned().unwrap_or_default()]),
        ),
        "sharing.watch" => Route::WatchFolders(strings(&args["paths"])),

        "sync.readPasswords" => host("BaySync", "readPasswords", json!([text(args, "profile")])),

        _ => Route::Unsupported,
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// The host calls that move shared-folder watching from `previous` to `next`: unwatch what left, watch what came.
pub fn watch_folders(previous: &[String], next: &[String]) -> Vec<HostCall> {
    let unwatch = previous
        .iter()
        .filter(|p| !next.contains(p))
        .map(|p| (p, false));
    let watch = next
        .iter()
        .filter(|p| !previous.contains(p))
        .map(|p| (p, true));
    unwatch
        .chain(watch)
        .map(|(path, on)| HostCall::new("BaySharedFolders", "watch", json!([path, on])))
        .collect()
}

/// How a content-blocker answer is reshaped into the macOS bridge's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockerReply {
    /// The host's state object, unchanged.
    State,
    /// `{}` once settled.
    Settled,
    /// `{"allowed": bool}`.
    Allowed,
    /// `{"id": string}` for an added list.
    ListId,
    /// `{"text": string}` for the user's filters.
    Text,
}

impl BlockerReply {
    /// The app's answer for the host's successful `value`.
    pub fn answer(self, value: Value) -> Value {
        match self {
            Self::State => value,
            Self::Settled => json!({}),
            Self::Allowed => json!({ "allowed": value == true }),
            Self::ListId => json!({ "id": value.as_str().unwrap_or_default() }),
            Self::Text => json!({ "text": value.as_str().unwrap_or_default() }),
        }
    }
}

/// A content-blocker command from Settings or site controls (the macOS bridge's names and argument objects) as
/// the host's `BayCEF` call; None for an unknown command.
pub fn content_blocker(command: &str, args: &Value) -> Option<(HostCall, BlockerReply)> {
    let on = |key: &str| Value::Bool(args[key] == true);
    let (method, call_args, reply) = match command {
        "state" => ("getContentBlocker", json!([]), BlockerReply::State),
        "setEnabled" => (
            "setContentBlockerEnabled",
            json!([on("enabled")]),
            BlockerReply::Settled,
        ),
        "setList" => (
            "setFilterListEnabled",
            json!([text(args, "id"), on("enabled")]),
            BlockerReply::Settled,
        ),
        "setAllowed" => (
            "setContentBlockerAllowed",
            json!([text(args, "host"), on("allowed")]),
            BlockerReply::Settled,
        ),
        "isAllowed" => (
            "isContentBlockerAllowed",
            json!([text(args, "host")]),
            BlockerReply::Allowed,
        ),
        "setPageAllowed" => (
            "setBlockedPageAllowed",
            json!([text(args, "host"), on("allowed"), on("remember")]),
            BlockerReply::Settled,
        ),
        "addList" => (
            "addFilterList",
            json!([text(args, "url"), text(args, "title")]),
            BlockerReply::ListId,
        ),
        "removeList" => (
            "removeFilterList",
            json!([text(args, "id")]),
            BlockerReply::Settled,
        ),
        "userFilters" => ("getUserFilters", json!([]), BlockerReply::Text),
        "setUserFilters" => (
            "setUserFilters",
            json!([text(args, "text")]),
            BlockerReply::Settled,
        ),
        _ => return None,
    };
    Some((HostCall::new("BayCEF", method, call_args), reply))
}

/// An HTTP request described as the macOS bridge takes it (`{url, method, headers: [[name, value]…], body}`) as the
/// host's cookie-less, cache-less fetch (`BayPlugins.fetch`: text bodies up to 5 MB, 60 s, safe headers only). Binary
/// bodies and answers need a host HTTP service that doesn't exist yet: the error says so.
pub fn http_request(json: &str) -> Result<HostCall, String> {
    let spec: Value = serde_json::from_str(json).map_err(|_| "invalid request".to_owned())?;
    if spec["binary"] == true || spec.get("bodyBase64").is_some() {
        return Err("unsupported: binary HTTP bodies need a host HTTP service".to_owned());
    }
    let url = spec["url"].as_str().ok_or("invalid request: no url")?;
    let mut headers = serde_json::Map::new();
    for pair in spec["headers"].as_array().into_iter().flatten() {
        if let (Some(name), Some(value)) = (pair[0].as_str(), pair[1].as_str()) {
            headers.insert(name.to_owned(), Value::String(value.to_owned()));
        }
    }
    Ok(HostCall::new(
        "BayPlugins",
        "fetch",
        json!([
            url,
            spec["method"].as_str().unwrap_or("GET"),
            headers,
            spec["body"].as_str()
        ]),
    ))
}

/// The bridge's answer for the host's fetch result: `{status, headers, body}`, or `{error}`.
pub fn http_answer(answer: Result<Value, String>) -> String {
    match answer {
        Ok(value) => {
            json!({ "status": value["status"], "headers": value["headers"], "body": value["body"] })
        }
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

/// The body of a successful (2xx) answer, as `fetch` gives it.
pub fn http_body(answer: Result<Value, String>) -> Option<String> {
    let value = answer.ok()?;
    let status = value["status"].as_u64()?;
    (200..300)
        .contains(&status)
        .then(|| value["body"].as_str().map(str::to_owned))
        .flatten()
}

/// An extension call (the macOS bridge's method, profile and argument object) as the host's `BayExtensions` call:
/// the same NNCore services answer both. None for a method the host doesn't take.
pub fn extension_call(method: &str, profile: &str, args: &Value) -> Option<HostCall> {
    let id = || text(args, "id");
    let call_args = match method {
        "list" | "searchEngineList" => json!([profile]),
        "install" => json!([text(args, "path"), profile]),
        "uninstall" | "reload" => json!([id(), profile]),
        "setEnabled" => json!([id(), profile, args["enabled"] == true]),
        "configure" => {
            let mut options = args.as_object().cloned().unwrap_or_default();
            options.remove("id");
            json!([id(), profile, options])
        }
        _ => return None,
    };
    let method = match method {
        "list" => "list",
        "searchEngineList" => "searchEngineList",
        "install" => "install",
        "uninstall" => "uninstall",
        "reload" => "reload",
        "setEnabled" => "setEnabled",
        _ => "configure",
    };
    Some(HostCall::new("BayExtensions", method, call_args))
}

/// The host modules whose events an app area hears.
pub fn event_modules(area: &str) -> &'static [&'static str] {
    match area {
        "notifications" | "updater" => &["BayApp"],
        "sharing" => &["BaySharedFolders"],
        "engine" => &["BayCEF"],
        "import" => &["BayImport"],
        _ => &[],
    }
}

/// What a host event becomes for the app.
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    /// Deliver this app event ("area.event") with its payload.
    Deliver(&'static str, Value),
    /// Ask the host, then deliver its answer as this app event (the updater's pending flag means its state changed).
    Refresh(HostCall, &'static str),
}

/// Translates the host's `event` from `module`; None for events no app area hears.
pub fn host_event(module: &str, event: &str, payload: Value) -> Option<HostEvent> {
    Some(match (module, event) {
        ("BayImport", "onImportEvent") => HostEvent::Deliver("import.progress", payload),
        ("BayCEF", "onTabStrip") => HostEvent::Deliver("engine.tabStrip", payload),
        ("BayApp", "onNotificationResponse") => {
            HostEvent::Deliver("notifications.response", payload)
        }
        ("BayApp", "onUpdatePending") => HostEvent::Refresh(updater_state(), "updater.changed"),
        ("BaySharedFolders", "onChange") => HostEvent::Deliver("sharing.folderChanged", payload),
        _ => return None,
    })
}

/// The area an app event belongs to ("updater" for "updater.changed").
pub fn area(name: &str) -> &str {
    name.split('.').next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(route: Route) -> HostCall {
        match route {
            Route::Host { call, .. } => call,
            other => panic!("not a host route: {other:?}"),
        }
    }

    #[test]
    fn notification_posts_pass_the_swift_options_whole() {
        let options = json!({"id": "n1", "title": "Hi", "tabId": "t"});
        assert_eq!(
            call(route("notifications.post", &options)),
            HostCall::new("BayApp", "postNotification", json!([options]))
        );
        assert_eq!(
            call(route("notifications.remove", &json!({"ids": ["a", "b"]}))).args,
            json!([["a", "b"]])
        );
    }

    #[test]
    fn opening_notification_settings_answers_true_like_swift() {
        assert_eq!(
            route("notifications.openSettings", &json!({})),
            Route::Host {
                call: HostCall::new("BayApp", "openNotificationSettings", json!([])),
                reply: Reply::Fixed(Value::Bool(true)),
            }
        );
    }

    #[test]
    fn updater_actions_answer_the_new_state() {
        for (args, method, call_args) in [
            (json!({"action": "check"}), "checkForUpdates", json!([])),
            (
                json!({"action": "installPending"}),
                "installPendingUpdate",
                json!([]),
            ),
            (
                json!({"action": "automaticChecks", "on": true}),
                "setAutomaticUpdateChecks",
                json!([true]),
            ),
            (
                json!({"action": "automaticDownloads"}),
                "setAutomaticUpdateDownloads",
                json!([false]),
            ),
            (
                json!({"action": "channel", "channel": "nightly"}),
                "setUpdateChannel",
                json!(["nightly"]),
            ),
        ] {
            assert_eq!(
                route("updater.action", &args),
                Route::Host {
                    call: HostCall::new("BayApp", method, call_args),
                    reply: Reply::Then(updater_state()),
                }
            );
        }
        assert_eq!(
            route("updater.action", &json!({"action": "?"})),
            Route::Unsupported
        );
    }

    #[test]
    fn local_file_verbs_become_positional_arguments() {
        let args = json!({"root": "/r", "relative": "a/b", "kind": "folder", "pinned": true});
        assert_eq!(
            call(route("localFiles.list", &args)).args,
            json!(["/r", "a/b"])
        );
        assert_eq!(
            call(route("localFiles.reconnect", &args)).args,
            json!(["/r", "folder"])
        );
        assert_eq!(call(route("localFiles.drag", &args)).method, "startDrag");
        assert_eq!(
            call(route("localFiles.drag", &args)).args,
            json!(["/r", "a/b"])
        );
    }

    #[test]
    fn apple_only_verbs_are_unsupported() {
        for verb in [
            "translate.available",
            "tidyTabs.status",
            "askPage.status",
            "import.safariAccess",
            "integration.start",
            "pinnedTile.render",
            "plugins.start",
            "webkit.start",
            "no.suchVerb",
        ] {
            assert_eq!(route(verb, &json!({})), Route::Unsupported, "{verb}");
        }
    }

    #[test]
    fn portable_import_verbs_keep_job_state_and_progress() {
        for verb in [
            "import.begin",
            "import.list",
            "import.chooseFile",
            "import.read",
            "import.write",
            "import.unlock",
            "import.forget",
            "import.extensions",
            "import.extension",
            "import.debug",
        ] {
            assert_eq!(route(verb, &json!({})), Route::Import, "{verb}");
        }
        let progress = json!({"jobId":"gpui-import-1/read-2", "kind":"history", "phase":"start", "processed":0});
        assert_eq!(event_modules("import"), ["BayImport"]);
        assert_eq!(
            host_event("BayImport", "onImportEvent", progress.clone()),
            Some(HostEvent::Deliver("import.progress", progress))
        );
    }

    #[test]
    fn folder_watching_follows_the_whole_set() {
        let (a, b, c) = ("/a".to_owned(), "/b".to_owned(), "/c".to_owned());
        assert_eq!(
            watch_folders(&[a.clone(), b.clone()], &[b.clone(), c.clone()]),
            vec![
                HostCall::new("BaySharedFolders", "watch", json!(["/a", false])),
                HostCall::new("BaySharedFolders", "watch", json!(["/c", true])),
            ]
        );
        assert!(watch_folders(std::slice::from_ref(&b), std::slice::from_ref(&b)).is_empty());
        assert_eq!(
            route("sharing.watch", &json!({"paths": ["/a", 3, "/c"]})),
            Route::WatchFolders(vec![a, c])
        );
    }

    #[test]
    fn content_blocker_commands_keep_the_bridge_answers() {
        let (call, reply) = content_blocker(
            "setPageAllowed",
            &json!({"host": "a.test", "allowed": true}),
        )
        .unwrap();
        assert_eq!(
            call,
            HostCall::new(
                "BayCEF",
                "setBlockedPageAllowed",
                json!(["a.test", true, false])
            )
        );
        assert_eq!(reply.answer(Value::Null), json!({}));
        let (call, reply) = content_blocker("isAllowed", &json!({"host": "a.test"})).unwrap();
        assert_eq!(call.args, json!(["a.test"]));
        assert_eq!(reply.answer(Value::Bool(true)), json!({"allowed": true}));
        assert_eq!(
            content_blocker("addList", &json!({"url": "https://l.test", "title": "L"}))
                .unwrap()
                .1
                .answer(json!("x")),
            json!({"id": "x"})
        );
        assert_eq!(
            content_blocker("userFilters", &json!({}))
                .unwrap()
                .1
                .answer(json!("||ad^")),
            json!({"text": "||ad^"})
        );
        assert_eq!(content_blocker("explode", &json!({})), None);
    }

    #[test]
    fn http_requests_use_the_host_fetch() {
        let call = http_request(r#"{"url":"https://a.test/x","method":"POST","headers":[["Accept","text/plain"]],"body":"hi"}"#)
            .unwrap();
        assert_eq!(
            call,
            HostCall::new(
                "BayPlugins",
                "fetch",
                json!(["https://a.test/x", "POST", {"Accept": "text/plain"}, "hi"])
            )
        );
        assert_eq!(
            http_request(r#"{"url":"https://a.test"}"#).unwrap().args[3],
            Value::Null
        );
        assert!(
            http_request(r#"{"url":"https://a.test","binary":true}"#)
                .unwrap_err()
                .starts_with("unsupported")
        );
        assert!(http_request("{").is_err());
        let answer = json!({"status": 404, "url": "https://a.test", "headers": {}, "body": "no"});
        assert_eq!(
            serde_json::from_str::<Value>(&http_answer(Ok(answer.clone()))).unwrap(),
            json!({"status": 404, "headers": {}, "body": "no"})
        );
        assert_eq!(http_answer(Err("network".into())), r#"{"error":"network"}"#);
        assert_eq!(http_body(Ok(answer)), None);
        assert_eq!(
            http_body(Ok(json!({"status": 200, "body": "ok"}))),
            Some("ok".into())
        );
    }

    #[test]
    fn extension_calls_put_the_profile_where_the_host_reads_it() {
        assert_eq!(
            extension_call("list", "p", &json!({})).unwrap().args,
            json!(["p"])
        );
        assert_eq!(
            extension_call("install", "p", &json!({"path": "/x"}))
                .unwrap()
                .args,
            json!(["/x", "p"])
        );
        assert_eq!(
            extension_call("setEnabled", "p", &json!({"id": "e", "enabled": true}))
                .unwrap()
                .args,
            json!(["e", "p", true])
        );
        assert_eq!(
            extension_call("configure", "p", &json!({"id": "e", "pinned": false}))
                .unwrap()
                .args,
            json!(["e", "p", {"pinned": false}])
        );
        assert_eq!(extension_call("explode", "p", &json!({})), None);
    }

    #[test]
    fn host_events_reach_their_areas() {
        let payload = json!({"path": "/shared"});
        assert_eq!(
            host_event("BaySharedFolders", "onChange", payload.clone()),
            Some(HostEvent::Deliver("sharing.folderChanged", payload))
        );
        assert_eq!(
            host_event("BayApp", "onUpdatePending", json!({"pending": null})),
            Some(HostEvent::Refresh(updater_state(), "updater.changed"))
        );
        assert_eq!(host_event("BayApp", "onSomethingElse", Value::Null), None);
        assert_eq!(area("notifications.response"), "notifications");
        assert_eq!(event_modules("updater"), ["BayApp"]);
        assert!(event_modules("translate").is_empty());
    }
}
