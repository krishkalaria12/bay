//! The app's service verbs (bay-engine-api's verbs.rs) on the Chromium host: the host module, method and positional
//! arguments each verb becomes (engine/chromium/src/chrome/browser/bay/desktop/native_contracts.g.h), and the host
//! events that come back as the app's. Portable, so macOS tests check the table.
//!
//! A verb with no Windows/Linux backend is [`Route::Unsupported`]: its caller gets null, which every caller already
//! treats as failure, and `platform::capabilities` turns the matching controls off. What's declared for Windows and
//! Linux has to agree (tests/integration/service_routes.rs).

use bay_engine_api::verbs::{Event, Verb};
use serde_json::{Value, json};

/// Native reconnect grants a descriptor under the original root alias; null is cancellation.
pub fn reconnect_answer(answer: Value) -> Result<bool, String> {
    if answer.is_null() {
        return Ok(false);
    }
    if answer["path"].as_str().is_some_and(|path| !path.is_empty())
        && matches!(answer["kind"].as_str(), Some("file" | "folder"))
    {
        Ok(true)
    } else {
        Err("Invalid local-file grant response".into())
    }
}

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
    /// Import from another browser, in process (import::native).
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
pub fn route(verb: Verb, args: &Value) -> Route {
    match verb {
        Verb::ImportBegin
        | Verb::ImportList
        | Verb::ImportRead
        | Verb::ImportWrite
        | Verb::ImportUnlock
        | Verb::ImportForget
        | Verb::ImportExtensions
        | Verb::ImportExtension
        | Verb::ImportDebug => Route::Import,
        Verb::AccessibilityStart => host("BayShell", "accessibilityPreferences", json!([])),

        Verb::NotificationsPermission => host("BayApp", "notificationPermission", json!([])),
        Verb::NotificationsRequest => host("BayApp", "requestNotificationPermission", json!([])),
        Verb::NotificationsPost => host("BayApp", "postNotification", json!([args])),
        Verb::NotificationsRemove => host(
            "BayApp",
            "removeNotifications",
            json!([args["ids"].as_array().cloned().unwrap_or_default()]),
        ),
        Verb::NotificationsOpenSettings => Route::Host {
            call: HostCall::new("BayApp", "openNotificationSettings", json!([])),
            reply: Reply::Fixed(Value::Bool(true)),
        },

        // The host starts its updater with the browser; both read the shared state.
        Verb::UpdaterState | Verb::UpdaterStart => Route::Host {
            call: updater_state(),
            reply: Reply::Answer,
        },
        Verb::UpdaterAction => updater_action(args),
        Verb::EngineTabStrips => host("BayCEF", "tabStrips", json!([])),
        Verb::EngineTabStripCommand => host(
            "BayCEF",
            "tabStripCommand",
            json!([args["id"], args["command"]]),
        ),
        Verb::ProfilesDeleteData => host(
            "BayCEF",
            "deleteProfileData",
            json!([text(args, "profile")]),
        ),

        Verb::LocalFilesInspect | Verb::LocalFilesList | Verb::LocalFilesOpen => host(
            "BayLocalFiles",
            match verb {
                Verb::LocalFilesInspect => "inspect",
                Verb::LocalFilesList => "list",
                _ => "open",
            },
            json!([text(args, "root"), text(args, "relative")]),
        ),
        Verb::LocalFilesReconnect => host(
            "BayLocalFiles",
            "reconnect",
            json!([text(args, "root"), text(args, "kind")]),
        ),
        Verb::LocalFilesDrag => host(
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
        Verb::LocalFilesDevDrop => host(
            "BayLocalFiles",
            "devDrop",
            json!([text(args, "window"), args["paths"].clone()]),
        ),

        Verb::SharingSaveText => host(
            "BayShell",
            "saveTextFile",
            json!([text(args, "name"), text(args, "text")]),
        ),
        Verb::SharingOpenText => host(
            "BayShell",
            "openTextFile",
            json!([args["extensions"].as_array().cloned().unwrap_or_default()]),
        ),
        Verb::SharingWatch => Route::WatchFolders(strings(&args["paths"])),

        Verb::SyncReadPasswords => host("BaySync", "readPasswords", json!([text(args, "profile")])),

        // What the app does without, or doesn't ask for: the declaration says why.
        Verb::AskPageAsk
        | Verb::AskPageStatus
        | Verb::CalendarShortDate
        | Verb::ImportSafariAccess
        | Verb::ImportSafari
        | Verb::ImportDiaStatus
        | Verb::ImportDiaTabs
        | Verb::ImportOpenDia
        | Verb::ImportSettings
        | Verb::IntegrationStart
        | Verb::IntegrationPublish
        | Verb::IntegrationScripts
        | Verb::IntegrationInvalidateScripts
        | Verb::IntegrationReply
        | Verb::IntegrationInspect
        | Verb::IntegrationIconChanged
        | Verb::LocalFilesGrant
        | Verb::LocalFilesWatch
        | Verb::LocalFilesScreenshots
        | Verb::NotificationsStart
        | Verb::NotificationsStandIn
        | Verb::OnboardingReduceMotion
        | Verb::OnboardingIntro
        | Verb::OnboardingMute
        | Verb::OnboardingIntroSkip
        | Verb::OnboardingIntroStop
        | Verb::OnboardingSystem
        | Verb::PagesDateText
        | Verb::PinnedTileRender
        | Verb::PluginsStart
        | Verb::PluginsStop
        | Verb::PluginsPost
        | Verb::SettingsIcon
        | Verb::SettingsGrouped
        | Verb::SettingsWatch
        | Verb::SharingFile
        | Verb::SharingLink
        | Verb::SharingFolder
        | Verb::SwitcherCapture
        | Verb::SwitcherFixture
        | Verb::SyncKitPdf
        | Verb::SyncKitPreview
        | Verb::TidyNamesAvailable
        | Verb::TidyNamesSuggest
        | Verb::TidyTabsStatus
        | Verb::TidyTabsGroup
        | Verb::TranslateAvailable
        | Verb::TranslateUserLanguages
        | Verb::TranslateLanguageName
        | Verb::TranslateDetect
        | Verb::TranslateStatus
        | Verb::TranslateSupportedLanguages
        | Verb::TranslatePrepare
        | Verb::TranslateBlocks
        | Verb::TranslateTexts
        | Verb::UpdaterLastCheck
        | Verb::UpdaterFixture
        | Verb::UpdaterActions
        | Verb::WebkitStart
        | Verb::WebkitResolvePermission
        | Verb::WebkitDownloadCommand
        | Verb::WebkitResolveExternalApp
        | Verb::WebkitExternalAppAllowances
        | Verb::WebkitRemoveExternalAppAllowance
        | Verb::WebkitEndPrivateSession
        | Verb::WebkitSitePermissions
        | Verb::WebkitSetSitePermission
        | Verb::WebkitClearBrowsingData
        | Verb::WebkitSetFraudWarnings
        | Verb::WebkitSetZoom
        | Verb::WebkitPasskeyAccess
        | Verb::WebkitRequestPasskeyAccess
        | Verb::WebkitSiteCookies
        | Verb::WebkitApplySiteCookies => Route::Unsupported,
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

/// The Mac request spec, preserved as header pairs and optional binary bodies.
/// The native service validates URL/header policy again before starting a loader.
pub fn http_request(id: u64, json: &str) -> Result<HostCall, String> {
    const MAX_BODY: usize = 5 * 1024 * 1024;
    if id == 0 || json.len() > 8 * 1024 * 1024 {
        return Err("invalid HTTP id or oversized request".into());
    }
    let spec: Value = serde_json::from_str(json).map_err(|_| "invalid HTTP request")?;
    let object = spec.as_object().ok_or("HTTP request must be an object")?;
    let url = spec["url"].as_str().ok_or("invalid HTTP URL")?;
    if url.len() > 8192 || url.is_empty() {
        return Err("invalid HTTP URL".into());
    }
    for key in ["binary", "redirects", "anonymous"] {
        if let Some(value) = object.get(key)
            && !value.is_boolean()
        {
            return Err(format!("{key} must be boolean"));
        }
    }
    if let Some(method) = object.get("method")
        && !method
            .as_str()
            .is_some_and(|value| !value.is_empty() && value.len() <= 64)
    {
        return Err("invalid HTTP method".into());
    }
    let text_body = object.get("body").filter(|value| !value.is_null());
    let encoded_body = object.get("bodyBase64").filter(|value| !value.is_null());
    if text_body.is_some() && encoded_body.is_some() {
        return Err("specify body or bodyBase64, not both".into());
    }
    if let Some(body) = text_body
        && !body.as_str().is_some_and(|value| value.len() <= MAX_BODY)
    {
        return Err("HTTP body must be text up to 5 MB".into());
    }
    if let Some(body) = encoded_body {
        use base64::Engine as _;
        let encoded = body.as_str().ok_or("HTTP bodyBase64 must be text")?;
        if encoded.len() > MAX_BODY.div_ceil(3) * 4
            || base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_or(true, |bytes| bytes.len() > MAX_BODY)
        {
            return Err("HTTP bodyBase64 must encode at most 5 MB".into());
        }
    }
    if let Some(limit) = object.get("maxResponseBytes")
        && !limit.as_u64().is_some_and(|value| value <= MAX_BODY as u64)
    {
        return Err("maxResponseBytes must be between 0 and 5242880".into());
    }
    if let Some(headers) = object.get("headers") {
        let pairs = headers.as_array().ok_or("HTTP headers must be pairs")?;
        let mut bytes = 0usize;
        if pairs.len() > 128 {
            return Err("too many HTTP headers".into());
        }
        for pair in pairs {
            let pair = pair.as_array().ok_or("invalid HTTP header pair")?;
            if pair.len() != 2 {
                return Err("invalid HTTP header pair".into());
            }
            let name = pair[0].as_str().ok_or("invalid HTTP header name")?;
            let value = pair[1].as_str().ok_or("invalid HTTP header value")?;
            bytes += name.len() + value.len();
            if bytes > 64 * 1024 {
                return Err("HTTP headers exceed 64 KB".into());
            }
        }
    }
    Ok(HostCall::new(
        "BayHttp",
        "request",
        json!([id.to_string(), spec]),
    ))
}

/// Cancels the native loader for this id. Completed/unknown ids are harmless.
pub fn http_cancel(id: u64) -> HostCall {
    HostCall::new("BayHttp", "cancel", json!([id.to_string()]))
}

/// Preserve the complete Mac-shaped answer, including final URL and binary body.
pub fn http_answer(answer: Result<Value, String>) -> String {
    match answer {
        Ok(value) => value,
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

/// The host module that sends `event`.
pub fn event_module(event: Event) -> Option<&'static str> {
    match event {
        Event::AccessibilityChanged => Some("BayShell"),
        Event::EngineTabStrip => Some("BayCEF"),
        Event::NotificationsResponse | Event::UpdaterChanged => Some("BayApp"),
        Event::SharingFolderChanged => Some("BaySharedFolders"),
        Event::IntegrationCommand
        | Event::IntegrationDock
        | Event::IntegrationReadScripts
        | Event::LocalFilesChanged
        | Event::PluginsExit
        | Event::PluginsMessage
        | Event::SettingsBlockerChanged
        | Event::SettingsColorsChanged
        | Event::SwitcherInput
        | Event::UpdaterOpenUrls
        | Event::WebkitOnDownload
        | Event::WebkitOnPermission
        | Event::WebkitOnPermissionDismissed => None,
    }
}

/// What a host event becomes for the app.
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    /// Deliver this app event with its payload.
    Deliver(Event, Value),
    /// Ask the host, then deliver its answer as this app event (the updater's pending flag means its state changed).
    Refresh(HostCall, Event),
}

/// Translates the host's `event` from `module`; None for events the app doesn't hear.
pub fn host_event(module: &str, event: &str, payload: Value) -> Option<HostEvent> {
    Some(match (module, event) {
        ("BayShell", "onAppEvent") if payload["type"] == "accessibility" => {
            HostEvent::Deliver(Event::AccessibilityChanged, payload)
        }
        ("BayCEF", "onTabStrip") => HostEvent::Deliver(Event::EngineTabStrip, payload),
        ("BayApp", "onNotificationResponse") => {
            HostEvent::Deliver(Event::NotificationsResponse, payload)
        }
        ("BayApp", "onUpdatePending") => HostEvent::Refresh(updater_state(), Event::UpdaterChanged),
        ("BaySharedFolders", "onChange") => {
            HostEvent::Deliver(Event::SharingFolderChanged, payload)
        }
        _ => return None,
    })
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
            call(route(Verb::NotificationsPost, &options)),
            HostCall::new("BayApp", "postNotification", json!([options]))
        );
        assert_eq!(
            call(route(
                Verb::NotificationsRemove,
                &json!({"ids": ["a", "b"]})
            ))
            .args,
            json!([["a", "b"]])
        );
    }

    #[test]
    fn opening_notification_settings_answers_true_like_swift() {
        assert_eq!(
            route(Verb::NotificationsOpenSettings, &json!({})),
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
                route(Verb::UpdaterAction, &args),
                Route::Host {
                    call: HostCall::new("BayApp", method, call_args),
                    reply: Reply::Then(updater_state()),
                }
            );
        }
        assert_eq!(
            route(Verb::UpdaterAction, &json!({"action": "?"})),
            Route::Unsupported
        );
    }

    #[test]
    fn local_file_verbs_become_positional_arguments() {
        let args = json!({"root": "/r", "relative": "a/b", "kind": "folder", "pinned": true});
        assert_eq!(
            call(route(Verb::LocalFilesList, &args)).args,
            json!(["/r", "a/b"])
        );
        assert_eq!(
            call(route(Verb::LocalFilesReconnect, &args)).args,
            json!(["/r", "folder"])
        );
        assert_eq!(call(route(Verb::LocalFilesDrag, &args)).method, "startDrag");
        assert_eq!(
            call(route(Verb::LocalFilesDrag, &args)).args,
            json!(["/r", "a/b"])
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
            route(Verb::SharingWatch, &json!({"paths": ["/a", 3, "/c"]})),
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
    fn http_preserves_text_binary_and_policy_options() {
        for spec in [
            json!({"url":"https://a.test/x", "body":null}),
            json!({"url":"https://a.test/x", "method":"POST", "headers":[["Accept","text/plain"]], "body":"hi"}),
            json!({"url":"https://a.test/x", "bodyBase64":"AP+A", "binary":true,
                "headers":[["X-Test","one"],["X-Test","two"]], "anonymous":true,
                "redirects":false, "maxResponseBytes":1024}),
        ] {
            let call = http_request(u64::MAX, &spec.to_string()).unwrap();
            assert_eq!(
                call,
                HostCall::new("BayHttp", "request", json!([u64::MAX.to_string(), spec]))
            );
        }
        assert_eq!(
            http_cancel(42),
            HostCall::new("BayHttp", "cancel", json!(["42"]))
        );
        for answer in [
            json!({"status":404,"url":"https://a.test","headers":{},"body":"no"}),
            json!({"status":200,"url":"https://a.test","headers":{},"bodyBase64":"AP+A"}),
        ] {
            assert_eq!(
                serde_json::from_str::<Value>(&http_answer(Ok(answer.clone()))).unwrap(),
                answer
            );
        }
        assert_eq!(
            http_answer(Err("cancelled".into())),
            r#"{"error":"cancelled"}"#
        );
        assert_eq!(http_body(Ok(json!({"status":404,"body":"failure"}))), None);
        assert_eq!(
            http_body(Ok(json!({"status":200,"body":"ok"}))),
            Some("ok".into())
        );
    }

    #[test]
    fn http_rejects_malformed_specs_and_limits() {
        for spec in [
            "{",
            "null",
            "[]",
            "{}",
            r#"{"url":1}"#,
            r#"{"url":"https://a.test","headers":[["x"]]}"#,
            r#"{"url":"https://a.test","headers":[["x",1]]}"#,
            r#"{"url":"https://a.test","body":1}"#,
            r#"{"url":"https://a.test","body":"x","bodyBase64":"eA=="}"#,
            r#"{"url":"https://a.test","bodyBase64":"!"}"#,
            r#"{"url":"https://a.test","binary":1}"#,
            r#"{"url":"https://a.test","redirects":"false"}"#,
            r#"{"url":"https://a.test","anonymous":null}"#,
            r#"{"url":"https://a.test","maxResponseBytes":-1}"#,
            r#"{"url":"https://a.test","maxResponseBytes":5242881}"#,
        ] {
            assert!(http_request(1, spec).is_err(), "{spec}");
        }
        assert!(http_request(0, r#"{"url":"https://a.test"}"#).is_err());
        assert!(
            http_request(
                1,
                &json!({"url":"https://a.test", "body":"x".repeat(5*1024*1024+1)}).to_string()
            )
            .is_err()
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
            Some(HostEvent::Deliver(Event::SharingFolderChanged, payload))
        );
        assert_eq!(
            host_event("BayApp", "onUpdatePending", json!({"pending": null})),
            Some(HostEvent::Refresh(updater_state(), Event::UpdaterChanged))
        );
        assert_eq!(host_event("BayApp", "onSomethingElse", Value::Null), None);
    }

    #[test]
    fn accessibility_preferences_route_and_adapt_app_events() {
        assert_eq!(
            route(Verb::AccessibilityStart, &json!({})),
            Route::Host {
                call: HostCall::new("BayShell", "accessibilityPreferences", json!([])),
                reply: Reply::Answer,
            }
        );
        let prefs = json!({
            "type": "accessibility",
            "reduceMotion": true,
            "increaseContrast": false,
        });
        assert_eq!(
            host_event("BayShell", "onAppEvent", prefs.clone()),
            Some(HostEvent::Deliver(Event::AccessibilityChanged, prefs))
        );
        assert_eq!(
            host_event(
                "BayShell",
                "onAppEvent",
                json!({"type": "appearance", "dark": true}),
            ),
            None
        );
    }
    #[test]
    fn reconnect_distinguishes_native_grants_cancellation_and_invalid_replies() {
        assert_eq!(reconnect_answer(Value::Null), Ok(false));
        for kind in ["file", "folder"] {
            assert_eq!(
                reconnect_answer(json!({"path":"/new/location", "name":"location", "kind":kind})),
                Ok(true)
            );
        }
        for invalid in [
            json!({"located":true}),
            json!({"path":"", "kind":"folder"}),
            json!({"path":"/file", "kind":"unknown"}),
        ] {
            assert!(reconnect_answer(invalid).is_err());
        }
    }
}
