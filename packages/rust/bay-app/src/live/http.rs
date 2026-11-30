//! The live folders' requests over the engine's network (bay_shell_request): no cookies or cache kept.

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use serde_json::{Value, json};

use bay_live::net::{Http, Request, Response};

/// Requests through the engine shell, answered on the main thread.
pub struct EngineHttp;

impl Http for EngineHttp {
    fn send(&self, request: Request) -> LocalBoxFuture<'_, Result<Response, ()>> {
        let spec = json!({
            "url": request.url,
            "method": request.method,
            "headers": request.headers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "body": request.body,
        });
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        bay_engine::macos::shell::request(&spec.to_string(), move |answer| {
            let _ = tx.send(answer);
        });
        async move {
            let answer: Value =
                serde_json::from_str(&rx.await.ok().flatten().ok_or(())?).map_err(|_| ())?;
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
