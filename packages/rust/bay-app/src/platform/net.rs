//! Cookie-less HTTP through the engine's network stack, cancellable while it runs.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::shell::{
    RequestToken, cancel_request, fetch, request, request_cancellable,
};

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

/// The host's fetch (BayPlugins.fetch, routes::http_request): text bodies only, no cancellation in the host, so a
/// cancelled request answers `{"error": "cancelled"}` at once and its late answer is dropped.
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod chromium {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use bay_engine::chromium::services as host;

    use crate::platform::services::routes;

    type Done = Box<dyn FnOnce(Option<String>)>;

    thread_local! {
        static PENDING: RefCell<(u64, HashMap<u64, Done>)> = RefCell::default();
    }

    /// A request `request_cancellable` sent, to cancel while it runs.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) struct RequestToken(u64);

    fn finish(token: u64, answer: Option<String>) {
        if let Some(done) = PENDING.with_borrow_mut(|(_, pending)| pending.remove(&token)) {
            done(answer);
        }
    }

    pub(crate) fn request_cancellable(
        json: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) -> RequestToken {
        let token = PENDING.with_borrow_mut(|(next, pending)| {
            *next += 1;
            pending.insert(*next, Box::new(done));
            *next
        });
        match routes::http_request(json) {
            Ok(call) => host::call(call.module, call.method, &call.args, move |answer| {
                finish(token, Some(routes::http_answer(answer)));
            }),
            Err(error) => finish(token, Some(routes::http_answer(Err(error)))),
        }
        RequestToken(token)
    }

    pub(crate) fn cancel_request(token: RequestToken) {
        finish(token.0, Some(r#"{"error":"cancelled"}"#.to_owned()));
    }

    pub(crate) fn request(json: &str, done: impl FnOnce(Option<String>) + 'static) {
        request_cancellable(json, done);
    }

    /// GETs `url`; the body of a 2xx answer, else None.
    pub(crate) fn fetch(url: &str, done: impl FnOnce(Option<String>) + 'static) {
        let spec = serde_json::json!({"url": url, "method": "GET"}).to_string();
        match routes::http_request(&spec) {
            Ok(call) => host::call(call.module, call.method, &call.args, move |answer| {
                done(routes::http_body(answer));
            }),
            Err(_) => done(None),
        }
    }
}
