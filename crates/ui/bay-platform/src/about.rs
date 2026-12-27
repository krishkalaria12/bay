//! What the app and its engine report about themselves: version, release-notes page, Chromium facts, components.

/// The app's marketing version ("1.6.2").
#[cfg(target_os = "macos")]
pub fn version() -> Option<String> {
    bay_engine::macos::shell::info_string("CFBundleShortVersionString")
}

/// The release-notes page this build links to.
#[cfg(target_os = "macos")]
pub fn release_notes_url() -> Option<String> {
    bay_engine::macos::shell::info_string("NNReleaseNotesURL")
}

#[cfg(target_os = "macos")]
pub use bay_engine::macos::shell::components;

#[cfg(target_os = "macos")]
pub fn engine_info(done: impl FnOnce(Option<serde_json::Value>) + 'static) {
    done(bay_engine::macos::shell::engine_info());
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use bay_engine::chromium::services as host;
    use serde_json::{Value, json};

    thread_local! {
        static INFO: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
        static REQUESTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn system_info() -> Option<Value> {
        if !REQUESTED.replace(true) {
            host::call("BayApp", "systemInfo", &json!([]), |answer| {
                if let Some(info) = answer.ok().filter(|info| info.is_object()) {
                    INFO.set(Some(info));
                    (crate::hooks::hooks().refresh_later)();
                }
            });
        }
        INFO.with_borrow(Clone::clone)
    }

    pub fn version() -> Option<String> {
        system_info()
            .and_then(|info| info["appVersion"].as_str().map(str::to_owned))
            .or_else(|| option_env!("BAY_APP_VERSION").map(str::to_owned))
    }

    /// Matches the existing desktop UI: no Changelog link unless the host supplies its page.
    pub fn release_notes_url() -> Option<String> {
        system_info().and_then(|info| {
            info["releaseNotesURL"]
                .as_str()
                .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
                .map(str::to_owned)
        })
    }

    pub fn engine_info(done: impl FnOnce(Option<Value>) + 'static) {
        host::call("BayCEF", "engineInfo", &json!([]), move |answer| {
            done(answer.ok())
        });
    }

    pub fn components(done: impl FnOnce(Option<Value>) + 'static) {
        host::call("BayCEF", "components", &json!([]), move |answer| {
            done(answer.ok())
        });
    }
}

/// Browser-wide protected playback component. An older host cannot install it.
pub fn widevine(
    action: &'static str,
    done: impl FnOnce(bay_runtime::page_engines::widevine::Status) + 'static,
) {
    use bay_runtime::page_engines::widevine::Status;
    #[cfg(any(target_os = "linux", feature = "chromium-host-tests"))]
    bay_engine::chromium::services::call(
        "BayCEF",
        "widevine",
        &serde_json::json!([action]),
        move |answer| {
            done(Status::from_host(
                answer.ok().as_ref().and_then(|s| s.as_str()),
            ));
        },
    );
    #[cfg(not(any(target_os = "linux", feature = "chromium-host-tests")))]
    {
        let _ = action;
        done(Status::Unavailable);
    }
}
