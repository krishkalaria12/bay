//! Native modal questions: confirmations, destructive confirmations, a line of text, the About panel. Answers come
//! through a callback on every desktop: the Chromium host's dialogs are asynchronous.

use super::services::ServiceParent;

/// A question with a confirming answer and Cancel; `suppression` adds "Don't ask me again". `done` hears
/// (confirmed, suppressed).
#[cfg(target_os = "macos")]
pub(crate) fn confirm(
    parent: ServiceParent,
    title: &str,
    message: &str,
    confirm: &str,
    suppression: Option<&str>,
    done: impl FnOnce(bool, bool) + 'static,
) {
    let _ = parent;
    let (confirmed, suppressed) =
        bay_engine::macos::shell::confirm(title, message, confirm, suppression);
    done(confirmed, suppressed);
}

/// A question before something that can't be undone, its confirming button marked destructive.
#[cfg(target_os = "macos")]
pub(crate) fn confirm_destructive(
    parent: ServiceParent,
    title: &str,
    message: &str,
    confirm: &str,
    done: impl FnOnce(bool) + 'static,
) {
    let _ = parent;
    done(bay_engine::macos::shell::confirm_destructive(
        title, message, confirm,
    ));
}

/// A line of text: what was typed, None when cancelled or left empty.
#[cfg(target_os = "macos")]
pub(crate) fn prompt(
    parent: ServiceParent,
    title: &str,
    message: &str,
    placeholder: &str,
    confirm: &str,
    done: impl FnOnce(Option<String>) + 'static,
) {
    let _ = parent;
    done(bay_engine::macos::shell::prompt(
        title,
        message,
        placeholder,
        confirm,
    ));
}

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::shell::about_panel;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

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
    use super::ServiceParent;
    use serde_json::json;

    pub(crate) fn confirm(
        parent: ServiceParent,
        title: &str,
        message: &str,
        confirm: &str,
        suppression: Option<&str>,
        done: impl FnOnce(bool, bool) + 'static,
    ) {
        let mut options = json!({"title": title, "message": message, "confirmTitle": confirm});
        if let Some(label) = suppression {
            options["suppression"] = json!(label);
        }
        parent.call("BayShell", "confirm", &json!([options]), move |answer| {
            let answer = answer.unwrap_or_default();
            done(answer["confirmed"] == true, answer["suppressed"] == true);
        });
    }

    pub(crate) fn confirm_destructive(
        parent: ServiceParent,
        title: &str,
        message: &str,
        confirm: &str,
        done: impl FnOnce(bool) + 'static,
    ) {
        let options = json!({"title": title, "message": message, "confirmTitle": confirm, "destructive": true});
        parent.call("BayShell", "confirm", &json!([options]), move |answer| {
            done(answer.is_ok_and(|a| a["confirmed"] == true));
        });
    }

    pub(crate) fn prompt(
        parent: ServiceParent,
        title: &str,
        message: &str,
        placeholder: &str,
        confirm: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        let options = json!({"title": title, "message": message, "placeholder": placeholder, "confirmTitle": confirm});
        parent.call("BayShell", "prompt", &json!([options]), move |answer| {
            done(
                answer
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .filter(|text| !text.is_empty()),
            );
        });
    }

    /// Windows and Linux have no About panel: Settings shows the version (capability-free: a no-op is the intent).
    pub(crate) fn about_panel() {
        eprintln!("bay: native About panel is unavailable; use Settings");
    }
}
