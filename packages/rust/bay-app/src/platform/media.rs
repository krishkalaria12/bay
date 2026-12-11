//! Media: playback commands, picture in picture, screen sharing, casting and image downloads.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::media::*;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

/// Captures the private route watcher's exact window; regular profiles use the coordinator.
pub(crate) fn watch_cast_routes(
    parent: Option<&crate::platform::shell::ChromeWindow>,
    profile: &str,
    done: impl FnOnce(bool) + 'static,
) {
    #[cfg(target_os = "macos")]
    {
        let _ = parent;
        bay_engine::macos::media::cast_watch_routes(profile);
        done(true);
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        use bay_engine::chromium::services;
        let args = serde_json::json!([profile]);
        if profile.starts_with("incognito:") {
            services::call_parented(
                parent.cloned(),
                "BayChromeUI",
                "watchCastRoutes",
                &args,
                move |answer| done(answer.is_ok()),
            );
        } else {
            services::call("BayChromeUI", "watchCastRoutes", &args, move |answer| {
                done(answer.is_ok())
            });
        }
    }
}

pub(crate) fn stop_cast_route(
    parent: Option<&crate::platform::shell::ChromeWindow>,
    profile: &str,
    route: &str,
) {
    #[cfg(target_os = "macos")]
    {
        let _ = (parent, profile);
        bay_engine::macos::media::terminate_cast_route(route);
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        if profile.starts_with("incognito:") {
            bay_engine::chromium::services::call_parented(
                parent.cloned(),
                "BayChromeUI",
                "terminateCastRoute",
                &serde_json::json!([route]),
                |answer| {
                    if let Err(error) = answer {
                        eprintln!("bay: terminateCastRoute failed: {error}");
                    }
                },
            );
        } else {
            crate::platform::page_host::send(
                "BayChromeUI",
                "terminateCastRoute",
                serde_json::json!([route]),
            );
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use bay_engine::chromium::services as host;
    use serde_json::json;

    use crate::platform::page_host::send;
    use crate::platform::shell::PageView;

    /// Cast dialog and route changes ("castDialog", "castRoutes") from the host's BayChromeUI events.
    pub(crate) fn on_cast_event(handler: impl Fn(&str, &str) + 'static) {
        host::subscribe("BayChromeUI", move |event, payload| match event {
            "onCastDialog" => handler("castDialog", &payload.to_string()),
            "onCastRoutes" => handler("castRoutes", &payload.to_string()),
            _ => {}
        });
    }

    pub(crate) fn command(page: &PageView, action: &str, seconds: f64) {
        crate::platform::page_host::send_page(page, "mediaCommand", json!([action, seconds]));
    }
    pub(crate) fn request_pip(page: &PageView, done: impl FnOnce(bool) + 'static) {
        page.call("requestPictureInPicture", &json!([]), move |answer| {
            done(answer.is_ok_and(|v| v == true))
        });
    }
    pub(crate) fn exit_pip(page: &PageView) {
        crate::platform::page_host::send_page(page, "exitPictureInPicture", json!([]));
    }
    pub(crate) fn run_script(page: &PageView, code: &str) {
        page.evaluate(code, |_| ());
    }
    pub(crate) fn set_auto_pip(page: &PageView, on: bool) {
        crate::platform::page_host::send_page(page, "setAutoPictureInPicture", json!([on]));
    }
    pub(crate) fn resolve_display_media(
        page: &PageView,
        request_id: &str,
        source_id: Option<&str>,
    ) {
        crate::platform::page_host::send_page(
            page,
            "resolveDisplayMedia",
            json!([request_id, source_id]),
        );
    }
    pub(crate) fn fetch_capture_source_id(
        page: &PageView,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        page.call("mediaCaptureSourceId", &json!([]), move |answer| {
            done(
                answer
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .filter(|s| !s.is_empty()),
            )
        });
    }
    pub(crate) fn download_image(
        page: &PageView,
        url: &str,
        max_pixels: i32,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        page.call("downloadImage", &json!([url, max_pixels]), move |answer| {
            done(answer.ok().filter(|v| !v.is_null()).map(|v| v.to_string()))
        });
    }

    pub(crate) fn set_display_media_picker(enabled: bool) {
        send("BayCEF", "setDisplayMediaPicker", json!([enabled]));
    }
    pub(crate) fn set_auto_pip_enabled(enabled: bool) {
        send("BayCEF", "setAutoPictureInPicture", json!([enabled]));
    }
    /// Screens and windows to share, as JSON; None unless the host answers at once.
    pub(crate) fn display_sources() -> Option<String> {
        host::ask("BayCEF", "displayMediaSources", &json!([]))
            .ok()
            .map(|v| v.to_string())
    }
    /// Shows the cast dialog for the tab's browser; true once asked.
    pub(crate) fn cast_show(browser_id: i64) -> bool {
        send("BayChromeUI", "showCastDialog", json!([browser_id]));
        true
    }
    pub(crate) fn cast_start(dialog_id: i64, sink: &str, mode: u32) {
        send(
            "BayChromeUI",
            "startCasting",
            json!([dialog_id, sink, mode]),
        );
    }
    pub(crate) fn cast_stop(dialog_id: i64, route: &str) {
        send("BayChromeUI", "stopCasting", json!([dialog_id, route]));
    }
    pub(crate) fn cast_close(dialog_id: i64) {
        send("BayChromeUI", "closeCastDialog", json!([dialog_id]));
    }
    /// The capturing app's bundle path is a Mac idea; the share bar shows no app icon here.
    pub(crate) fn app_path(_pid: i64) -> Option<String> {
        None
    }
    pub(crate) fn share_tab_instead(capturer: i64, target: i64) -> bool {
        host::ask(
            "BayChromeUI",
            "changeCaptureSource",
            &json!([capturer, target]),
        )
        .is_ok()
    }
    pub(crate) fn stop_capture(browser_id: i64) -> bool {
        host::ask("BayChromeUI", "stopCapture", &json!([browser_id])).is_ok()
    }
}
