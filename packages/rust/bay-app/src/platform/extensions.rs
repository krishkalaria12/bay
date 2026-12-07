//! Chromium extensions: their events, calls, unpacked folders, prompts, actions and side panels.

use super::services::ServiceParent;

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::extensions::{
    action_states, call, execute_action, on_event, resolve_prompt, set_host, side_panel_url,
};

/// Load Unpacked's folder picker: the chosen folder, None when cancelled.
#[cfg(target_os = "macos")]
pub(crate) fn choose_folder(parent: ServiceParent, done: impl FnOnce(Option<String>) + 'static) {
    let _ = parent;
    done(bay_engine::macos::extensions::choose_folder());
}

#[cfg(target_os = "macos")]
pub(crate) fn inspect(path: &str, done: impl FnOnce(Option<String>) + 'static) {
    done(bay_engine::macos::extensions::inspect(path));
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use super::ServiceParent;
    use bay_engine::chromium::services as host;
    use serde_json::{Value, json};

    use crate::platform::page_host::{page_unsupported, send};
    use crate::platform::services::routes;
    use crate::platform::shell::PageView;

    /// The host's extension events ("onChanged", "onInstallPrompt"), with their JSON.
    pub(crate) fn on_event(handler: impl Fn(&str, &str) + 'static) {
        host::subscribe("BayExtensions", move |event, payload| {
            handler(event, &payload.to_string())
        });
    }

    /// An extension call (routes::extension_call); `done` gets the JSON answer, `{error}` on failure.
    pub(crate) fn call(
        method: &str,
        profile: &str,
        args: &Value,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        let Some(call) = routes::extension_call(method, profile, args) else {
            return done(Some(
                json!({ "error": format!("no extension method {method}") }).to_string(),
            ));
        };
        host::call(call.module, call.method, &call.args, move |answer| {
            done(Some(match answer {
                Ok(value) => value.to_string(),
                Err(error) => json!({ "error": error }).to_string(),
            }))
        });
    }

    pub(crate) fn choose_folder(
        parent: ServiceParent,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        parent.call("BayExtensions", "chooseFolder", &json!([]), move |answer| {
            done(answer.ok().and_then(|v| v.as_str().map(str::to_owned)))
        });
    }

    /// The unpacked extension's manifest facts as JSON; None unless the host answers at once.
    pub(crate) fn inspect(path: &str, done: impl FnOnce(Option<String>) + 'static) {
        host::call(
            "BayExtensions",
            "inspectUnpacked",
            &json!([path]),
            move |answer| done(answer.ok().map(|v| v.to_string())),
        );
    }

    pub(crate) fn resolve_prompt(request_id: &str, accepted: bool) {
        send(
            "BayExtensions",
            "resolveInstallPrompt",
            json!([request_id, accepted]),
        );
    }

    /// Toolbar action states as JSON; None unless the host answers at once.
    pub(crate) fn action_states(browser_id: i64, ids: &[String]) -> Option<String> {
        host::ask("BayChromeUI", "actionStates", &json!([browser_id, ids]))
            .ok()
            .map(|v| v.to_string())
    }

    pub(crate) fn side_panel_url(browser_id: i64, extension_id: &str) -> Option<String> {
        host::ask(
            "BayChromeUI",
            "sidePanelURL",
            &json!([browser_id, extension_id]),
        )
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
    }

    pub(crate) fn set_host(_page: &PageView, _kind: &str) {
        page_unsupported("extensions::set_host");
    }

    pub(crate) fn execute_action(_page: &PageView, _extension_id: &str) -> Option<String> {
        page_unsupported("extensions::execute_action");
        None
    }
}
