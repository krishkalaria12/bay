//! The live folders' requests over the engine's network (bay_host_request): no cookies or cache kept. Each says whose
//! it is, so it's cancelled when its folder or account goes.

use std::cell::RefCell;

use bay_platform::net::RequestToken;
use bay_platform::net::cancel_request;
use bay_platform::net::request_cancellable;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use serde_json::{Value, json};

use bay_live::net::{Http, Request, Response};

struct Sent {
    token: RequestToken,
    source: String,
    folder: Option<String>,
}

thread_local! {
    static SENT: RefCell<Vec<Sent>> = const { RefCell::new(Vec::new()) };
}

/// Requests through the engine host, answered on the main thread: a source's, for a folder's refresh or a sign-in.
pub struct EngineHttp {
    source: String,
    folder: Option<String>,
    attempt: Option<super::connection::Attempt>,
    generation: Option<u64>,
}

impl EngineHttp {
    /// A folder's refresh asking one of its sources.
    pub fn folder(folder: &str, source: &str) -> Self {
        Self {
            source: source.to_owned(),
            folder: Some(folder.to_owned()),
            attempt: None,
            generation: super::with(|m| {
                bay_live::sources::requires_account(source).then(|| m.account_gen(source))
            })
            .flatten(),
        }
    }

    /// An account being connected.
    pub fn account(source: &str, attempt: &super::connection::Attempt) -> Self {
        Self {
            source: source.to_owned(),
            folder: None,
            attempt: Some(attempt.clone()),
            generation: None,
        }
    }
}

fn cancel(which: impl Fn(&Sent) -> bool) {
    let tokens: Vec<RequestToken> =
        SENT.with_borrow(|sent| sent.iter().filter(|s| which(s)).map(|s| s.token).collect());
    tokens.into_iter().for_each(cancel_request);
}

/// Cancels what a folder's refresh still asks: the folder is gone.
pub fn cancel_folder(folder: &str) {
    cancel(|s| s.folder.as_deref() == Some(folder));
}

/// Cancels everything asked of a source: its account is disconnected.
pub fn cancel_source(source: &str) {
    cancel(|s| s.source == source);
}

/// Cancels a source's sign-in, not the folders' refreshes.
pub fn cancel_sign_in(source: &str) {
    cancel(|s| s.source == source && s.folder.is_none());
}

/// How many requests are out, for the harness.
#[cfg(feature = "harness")]
pub fn running() -> usize {
    SENT.with_borrow(Vec::len)
}

/// A request in `SENT` while its answer is awaited; dropped before, it's cancelled.
struct Waiting(RequestToken);

impl Drop for Waiting {
    fn drop(&mut self) {
        SENT.with_borrow_mut(|sent| sent.retain(|s| s.token != self.0));
        cancel_request(self.0);
    }
}

impl Http for EngineHttp {
    fn send(&self, request: Request) -> LocalBoxFuture<'_, Result<Response, ()>> {
        let current = self.attempt.as_ref().is_none_or(|attempt| attempt.active())
            && self.generation.is_none_or(|generation| {
                super::with(|m| m.account_current(&self.source, generation)) == Some(true)
            });
        if !current {
            return async { Err(()) }.boxed_local();
        }
        let mut spec = json!({
            "url": request.url,
            "method": request.method,
            "headers": request.headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "body": request.body,
        });
        if !bay_live::sources::requires_account(&self.source) {
            spec["anonymous"] = json!(true);
            spec["redirects"] = json!(false);
            spec["maxResponseBytes"] = json!(bay_live::feed::MAX_BYTES);
        }
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        let token = request_cancellable(&spec.to_string(), move |answer| {
            let _ = tx.send(answer);
        });
        SENT.with_borrow_mut(|sent| {
            sent.push(Sent {
                token,
                source: self.source.clone(),
                folder: self.folder.clone(),
            })
        });
        let waiting = Waiting(token);
        async move {
            let answer = rx.await.ok().flatten();
            drop(waiting);
            let answer: Value = serde_json::from_str(&answer.ok_or(())?).map_err(|_| ())?;
            if answer.get("error").is_some() {
                return Err(());
            }
            Ok(Response {
                status: answer.get("status").and_then(Value::as_u64).unwrap_or(0) as u16,
                headers: answer
                    .get("headers")
                    .and_then(Value::as_object)
                    .map(|h| {
                        h.iter()
                            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                            .collect()
                    })
                    .unwrap_or_default(),
                body: answer
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        }
        .boxed_local()
    }
}
