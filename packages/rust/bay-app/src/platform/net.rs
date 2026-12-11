//! Cookie-less HTTP through the engine's network stack, cancellable while it runs.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::shell::{
    RequestToken, cancel_request, fetch, request, request_cancellable,
};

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
    use std::cell::Cell;

    #[cfg(not(test))]
    use bay_engine::chromium::{defer, services as host};
    #[cfg(test)]
    use tests::transport::{defer, host};

    use crate::platform::services::routes;

    thread_local! {
        // Never reset on adapter recreation: the same HostSession rejects reused
        // IDs, and a late cancel must never affect a newer request.
        static NEXT: Cell<u64> = const { Cell::new(0) };
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) struct RequestToken(u64);

    pub(crate) fn request_cancellable(
        json: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) -> RequestToken {
        let id = NEXT.with(|next| {
            let id = next.get().checked_add(1);
            if let Some(id) = id {
                next.set(id);
            }
            id
        });
        let Some(id) = id else {
            defer(move || {
                done(Some(routes::http_answer(Err(
                    "HTTP request ids exhausted".into()
                ))))
            });
            return RequestToken(0);
        };
        match routes::http_request(id, json) {
            Ok(call) => host::call(call.module, call.method, &call.args, move |answer| {
                done(Some(routes::http_answer(answer)));
            }),
            // Service calls queue their replies. Local validation must do so too
            // before a caller can touch App or GPUI entities.
            Err(error) => defer(move || done(Some(routes::http_answer(Err(error))))),
        }
        RequestToken(id)
    }

    pub(crate) fn cancel_request(token: RequestToken) {
        if token.0 != 0 {
            let call = routes::http_cancel(token.0);
            host::call(call.module, call.method, &call.args, |_| {});
        }
    }

    pub(crate) fn request(json: &str, done: impl FnOnce(Option<String>) + 'static) {
        request_cancellable(json, done);
    }

    /// GETs `url`; the body of a 2xx answer, else None.
    pub(crate) fn fetch(url: &str, done: impl FnOnce(Option<String>) + 'static) {
        let spec = serde_json::json!({"url": url, "method": "GET"}).to_string();
        request(&spec, move |answer| {
            let answer = answer
                .and_then(|answer| serde_json::from_str(&answer).ok())
                .ok_or_else(|| "no answer".into());
            done(routes::http_body(answer));
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::{Value, json};
        use std::{cell::RefCell, rc::Rc};

        // Mock the existing queued HostSession transport, not a network stack.
        pub(super) mod transport {
            use super::*;
            type Done = Box<dyn FnOnce(Result<Value, String>)>;
            thread_local! {
                pub static CALLS: RefCell<Vec<(String, Value)>> = const { RefCell::new(Vec::new()) };
                static TASKS: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
                static REQUESTS: RefCell<std::collections::HashMap<String, Done>> = RefCell::default();
            }
            pub fn defer(done: impl FnOnce() + 'static) {
                TASKS.with_borrow_mut(|tasks| tasks.push(Box::new(done)));
            }
            pub fn complete(id: &str, answer: Result<Value, String>) {
                let done = REQUESTS.with_borrow_mut(|requests| requests.remove(id));
                if let Some(done) = done {
                    defer(move || done(answer));
                }
            }
            pub fn drain() {
                loop {
                    let tasks = TASKS.with_borrow_mut(std::mem::take);
                    if tasks.is_empty() {
                        break;
                    }
                    for task in tasks {
                        task();
                    }
                }
            }
            pub fn teardown() {
                let requests = REQUESTS.with_borrow_mut(std::mem::take);
                for (_, done) in requests {
                    defer(move || done(Err("host stopped".into())));
                }
            }
            pub mod host {
                use super::*;
                pub fn call(
                    module: &str,
                    method: &str,
                    args: &Value,
                    done: impl FnOnce(Result<Value, String>) + 'static,
                ) {
                    assert_eq!(module, "BayHttp");
                    CALLS.with_borrow_mut(|calls| calls.push((method.into(), args.clone())));
                    let id = args[0].as_str().unwrap().to_owned();
                    match method {
                        "request" => REQUESTS.with_borrow_mut(|requests| {
                            requests.insert(id, Box::new(done));
                        }),
                        "cancel" => {
                            complete(&id, Err("cancelled".into()));
                            defer(move || done(Ok(Value::Null)));
                        }
                        _ => panic!("unexpected HTTP method"),
                    }
                }
            }
        }

        #[test]
        fn cancellation_reaches_native_and_completes_only_after_queue_drains() {
            let answers = Rc::new(RefCell::new(Vec::new()));
            let output = answers.clone();
            let token = request_cancellable(r#"{"url":"https://a.test"}"#, move |answer| {
                output.borrow_mut().push(answer)
            });
            cancel_request(token);
            assert!(answers.borrow().is_empty());
            transport::CALLS.with_borrow(|calls| {
                assert_eq!(
                    calls.last(),
                    Some(&("cancel".into(), json!([token.0.to_string()])))
                );
            });
            transport::complete(
                &token.0.to_string(),
                Ok(json!({"status":200,"body":"late"})),
            );
            transport::drain();
            assert_eq!(
                *answers.borrow(),
                vec![Some(r#"{"error":"cancelled"}"#.into())]
            );
            cancel_request(token);
            transport::drain();
            assert_eq!(answers.borrow().len(), 1);
        }

        #[test]
        fn success_and_teardown_win_once_and_ids_keep_increasing() {
            let answers = Rc::new(RefCell::new(Vec::new()));
            let output = answers.clone();
            let first =
                request_cancellable(r#"{"url":"https://a.test","binary":true}"#, move |answer| {
                    output.borrow_mut().push(answer)
                });
            let body =
                json!({"status":404,"headers":{},"url":"https://a.test","bodyBase64":"AP+A"});
            transport::complete(&first.0.to_string(), Ok(body.clone()));
            cancel_request(first);
            let output = answers.clone();
            let second = request_cancellable(r#"{"url":"https://b.test"}"#, move |answer| {
                output.borrow_mut().push(answer)
            });
            assert!(second.0 > first.0);
            transport::teardown();
            transport::complete(
                &second.0.to_string(),
                Ok(json!({"status":200,"body":"late"})),
            );
            assert!(answers.borrow().is_empty());
            transport::drain();
            let answers = answers.borrow();
            assert_eq!(answers.len(), 2);
            assert_eq!(answers[0], Some(body.to_string()));
            assert_eq!(answers[1], Some(r#"{"error":"host stopped"}"#.into()));
        }

        #[test]
        fn malformed_local_requests_are_queued_without_a_native_call() {
            let answer = Rc::new(RefCell::new(None));
            let output = answer.clone();
            let before = transport::CALLS.with_borrow(Vec::len);
            request("{", move |value| *output.borrow_mut() = Some(value));
            assert!(answer.borrow().is_none());
            assert_eq!(transport::CALLS.with_borrow(Vec::len), before);
            transport::drain();
            assert!(
                answer
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .contains("error")
            );
        }
    }
}
