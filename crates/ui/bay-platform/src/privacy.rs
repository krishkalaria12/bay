//! Privacy and browsing data: the content blocker, clearing data, exporting passwords and blocked-page overrides.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::shell::{allow_blocked_page, clear_browsing_data, content_blocker};

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

#[cfg(target_os = "macos")]
pub fn export_passwords(
    _parent: crate::services::ServiceParent,
    profile: &str,
    done: impl FnOnce(serde_json::Value) + 'static,
) {
    bay_engine::macos::shell::export_passwords(profile, done);
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
mod chromium {
    use bay_engine::chromium::services as host;
    use serde_json::{Value, json};

    use crate::services::routes;

    /// A content-blocker command (routes::content_blocker); `done` gets the macOS bridge's answer shape, with
    /// "error" when it failed.
    pub fn content_blocker(command: &str, args: Value, done: impl FnOnce(Value) + 'static) {
        let Some((call, reply)) = routes::content_blocker(command, &args) else {
            return done(json!({ "error": format!("no content blocker command {command}") }));
        };
        host::call(call.module, call.method, &call.args, move |answer| {
            done(match answer {
                Ok(value) => reply.answer(value),
                Err(error) => json!({ "error": error }),
            })
        });
    }

    /// Clears Chromium's data of these kinds since `since` (ms; None: all time); `done` gets the kinds that couldn't
    /// be cleared. There is no second engine here.
    pub fn clear_browsing_data(
        profile: &str,
        types: &[&str],
        since: Option<f64>,
        done: impl FnOnce(Vec<String>) + 'static,
    ) {
        let all: Vec<String> = types.iter().map(|kind| (*kind).to_owned()).collect();
        host::call(
            "BayCEF",
            "clearBrowsingData",
            &json!([profile, types, since]),
            move |answer| done(if answer.is_ok() { Vec::new() } else { all }),
        );
    }

    /// Chrome's password CSV for a profile; `done` gets `{status, path?}`.
    pub fn export_passwords(
        parent: crate::services::ServiceParent,
        profile: &str,
        done: impl FnOnce(Value) + 'static,
    ) {
        parent.call(
            "BayCEF",
            "exportPasswords",
            &json!([profile]),
            move |answer| {
                done(match answer {
                    Ok(value) if value.is_object() => value,
                    Ok(Value::Null) => json!({ "status": "cancelled" }),
                    Ok(path) => json!({ "status": "exported", "path": path }),
                    Err(_) => json!({ "status": "writeFailed" }),
                })
            },
        );
    }

    /// Visit Anyway on a page the content blocker stopped on `host` (BayCEF.setBlockedPageAllowed).
    pub fn allow_blocked_page(
        site: &str,
        remember: bool,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        host::call(
            "BayCEF",
            "setBlockedPageAllowed",
            &json!([site, true, remember]),
            move |answer| done(answer.err()),
        );
    }
}
