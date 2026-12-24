//! `bay exec`: run the user's TypeScript/JavaScript against Bay, with top-level await.
//!
//! The code runs in an embedded QuickJS, and the objects it sees (`tab`, `tabs`, `newTab`, `browser`, …) are
//! prelude.js's port of browser.ts, talking to Bay over the CDP connection this module keeps. The value of the last
//! expression is printed: strings as they are, anything else inspected, or JSON with `--json`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

#[path = "runtime.rs"]
mod runtime;

use base64::Engine;
use rquickjs::context::EvalOptions;
use rquickjs::function::Async;
use rquickjs::{AsyncContext, AsyncRuntime, Function, Promise};
use serde_json::{Value, json};

use crate::cdp::{Cdp, CdpFailure};
use crate::endpoint::Endpoint;
use crate::util::home_dir;

#[derive(Debug, Clone)]
pub struct ExecOptions {
    pub endpoint: Endpoint,
    pub filename: String,
    /// Where Bay's data lives for `pinned()`/`history()`; `None` when only `--ws`/`--port` said where Bay is.
    pub root: Option<String>,
    pub timeout_seconds: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct RunValue {
    pub text: Option<String>,
    pub json: Option<String>,
}

#[derive(Debug)]
pub enum ExecFailure {
    /// The code does not parse; the user fixes it before Bay is reached.
    Syntax(String),
    /// Bay could not be reached, or the connection was lost.
    Endpoint(String),
    /// The code raised, or the run itself went wrong.
    User(String),
    /// The run did not finish in its time.
    Timeout(f64),
    /// Ctrl-C.
    Interrupted,
    /// A bug in the command.
    Internal(String),
}

struct Bridge {
    cdp: Cdp,
    root: Option<String>,
}

/// Runs the code and gives back its value. The connection belongs to the run and is closed however it ends.
pub async fn run(source: &str, options: ExecOptions) -> Result<RunValue, ExecFailure> {
    let prepared = crate::transform::prepare(source, &options.filename)
        .map_err(|error| ExecFailure::Syntax(error.0))?;
    let script = run_script(&prepared, &options.filename);
    let runtime = AsyncRuntime::new().map_err(|error| ExecFailure::Internal(error.to_string()))?;
    let timeout = options.timeout_seconds;
    let deadline = timeout
        .map(|seconds| {
            Duration::try_from_secs_f64(seconds)
                .ok()
                .and_then(|duration| Instant::now().checked_add(duration))
                .ok_or_else(|| ExecFailure::Internal("invalid timeout".to_owned()))
        })
        .transpose()?;
    let interrupt = runtime::Interrupt::new().map_err(ExecFailure::Internal)?;
    let interrupt_flag = interrupt.flag.clone();
    runtime
        .set_interrupt_handler(Some(Box::new(bay_script_engine::interrupt_handler(
            interrupt_flag,
            deadline,
        ))))
        .await;
    let interrupt_event = interrupt.event.clone();
    let context = AsyncContext::full(&runtime)
        .await
        .map_err(|error| ExecFailure::Internal(error.to_string()))?;
    let cdp = Cdp::new();
    let bridge = Bridge {
        cdp: cdp.clone(),
        root: options.root.clone(),
    };
    let home = home_dir().to_string_lossy().into_owned();
    let endpoint = json!({
        "ws": options.endpoint.ws,
        "source": options.endpoint.source,
        "explicit": options.endpoint.explicit,
        "active": options.endpoint.active,
    });
    let root = options.root.clone();
    let cdp_for_run = cdp.clone();

    let outcome = context
        .async_with(async move |ctx| {
            install(&ctx, bridge, endpoint, root, options.filename.clone(), home)
                .map_err(|error| describe(&ctx, error))?;

            let promise: Promise = ctx
                .eval_with_options(script, sloppy())
                .map_err(|error| describe(&ctx, error))?;
            let future = promise.into_future::<String>();
            tokio::pin!(future);

            let closed = cdp_for_run.closed();
            tokio::pin!(closed);

            let selected = if let (Some(seconds), Some(at)) = (timeout, deadline) {
                let deadline = tokio::time::sleep_until(tokio::time::Instant::from_std(at));
                tokio::pin!(deadline);

                tokio::select! {
                    value = &mut future => Selected::Done(value?),
                    () = &mut closed => Selected::Closed,
                    () = &mut deadline => Selected::Timeout(seconds),
                    () = interrupt_event.notified() => Selected::Interrupted,
                }
            } else {
                tokio::select! {
                    value = &mut future => Selected::Done(value?),
                    () = &mut closed => Selected::Closed,
                    () = interrupt_event.notified() => Selected::Interrupted,
                }
            };

            Ok::<_, rquickjs::Error>(selected)
        })
        .await;

    let interrupted = interrupt.flag.load(std::sync::atomic::Ordering::SeqCst);
    let expired = deadline.is_some_and(|deadline| Instant::now() >= deadline);
    runtime.set_interrupt_handler(None).await;
    let _ = cdp.close().await;
    if interrupted {
        return Err(ExecFailure::Interrupted);
    }
    if expired {
        return Err(ExecFailure::Timeout(timeout.unwrap_or_default()));
    }

    let selected = outcome
        .map_err(|error| ExecFailure::Internal(error.to_string()))?
        .map_err(|error| ExecFailure::Internal(error.to_string()))?;

    match selected {
        Selected::Done(value) => interpret(&value, &options.endpoint),
        Selected::Closed => Err(ExecFailure::Endpoint(format!(
            "lost the connection to {}",
            options.endpoint.source
        ))),
        Selected::Timeout(seconds) => Err(ExecFailure::Timeout(seconds)),
        Selected::Interrupted => Err(ExecFailure::Interrupted),
    }
}

enum Selected {
    Done(String),
    Closed,
    Timeout(f64),
    Interrupted,
}

/// Code runs in sloppy mode, so `with (scope) { … }` is allowed.
fn sloppy() -> EvalOptions {
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options
}

/// What a QuickJS failure says: its error's name and message, then where it was thrown (QuickJS keeps only that part in
/// `stack`).
pub fn error_text(ctx: &rquickjs::Ctx<'_>, error: &rquickjs::Error) -> String {
    if !matches!(error, rquickjs::Error::Exception) {
        return error.to_string();
    }

    let caught = ctx.catch();
    let Some(exception) = caught.as_exception() else {
        return caught
            .as_string()
            .and_then(|text| text.to_string().ok())
            .unwrap_or_else(|| "the JavaScript raised".to_owned());
    };
    let name = exception
        .get::<_, String>("name")
        .unwrap_or_else(|_| "Error".to_owned());
    let message = exception.message().unwrap_or_default();
    let stack = exception.stack().unwrap_or_default();

    format!("{name}: {message}\n{stack}").trim_end().to_owned()
}

fn describe(ctx: &rquickjs::Ctx<'_>, error: rquickjs::Error) -> rquickjs::Error {
    if !matches!(error, rquickjs::Error::Exception) {
        return error;
    }

    let text = error_text(ctx, &error);
    rquickjs::Error::new_from_js_message("bay", "JavaScript", text)
}

fn run_script(prepared: &str, filename: &str) -> String {
    let source_url = filename.replace(' ', "%20");

    format!(
        r#"
(async () => {{
  try {{
    await __bayPrepare();
    const value = await (function (scope) {{ with (scope) {{
{prepared}
    }} }})(globalThis.__bayScope);
    return JSON.stringify({{ ok: true, text: bayText(value), json: bayJson(value) }});
  }} catch (error) {{
    return JSON.stringify({{
      ok: false,
      name: (error && error.name) || "Error",
      message: String((error && error.message) || error),
      stack: bayErrorText(error),
      endpoint: error instanceof EndpointError,
      forbidden: error instanceof ForbiddenCommand,
    }});
  }}
}})()
//# sourceURL={source_url}
"#
    )
}

fn interpret(envelope: &str, endpoint: &Endpoint) -> Result<RunValue, ExecFailure> {
    let envelope: Value =
        serde_json::from_str(envelope).map_err(|error| ExecFailure::Internal(error.to_string()))?;

    if envelope.get("ok").and_then(Value::as_bool) == Some(true) {
        let text = envelope
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let json = envelope
            .get("json")
            .and_then(Value::as_str)
            .map(str::to_owned);

        return Ok(RunValue { text, json });
    }

    let message = envelope
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the run failed")
        .to_owned();
    let stack = envelope
        .get("stack")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let is_endpoint = envelope.get("endpoint").and_then(Value::as_bool) == Some(true);
    let forbidden = envelope.get("forbidden").and_then(Value::as_bool) == Some(true);

    if is_endpoint {
        return Err(ExecFailure::Endpoint(message));
    }

    if forbidden {
        return Err(ExecFailure::User(message));
    }

    let _ = endpoint;
    Err(ExecFailure::User(if stack.is_empty() {
        message
    } else {
        stack
    }))
}

fn install(
    ctx: &rquickjs::Ctx<'_>,
    bridge: Bridge,
    endpoint: Value,
    root: Option<String>,
    filename: String,
    home: String,
) -> Result<(), rquickjs::Error> {
    let globals = ctx.globals();

    let call_bridge = Bridge {
        cdp: bridge.cdp.clone(),
        root: bridge.root.clone(),
    };
    let call = Function::new(
        ctx.clone(),
        Async(move |op: String, arg: String| {
            let bridge = Bridge {
                cdp: call_bridge.cdp.clone(),
                root: call_bridge.root.clone(),
            };

            async move { host_call(&bridge, &op, &arg).await }
        }),
    )?;

    let event_cdp = bridge.cdp.clone();
    let next_event = Function::new(
        ctx.clone(),
        Async(move || {
            let cdp = event_cdp.clone();

            async move { cdp.next_event().await.to_string() }
        }),
    )?;

    let log = Function::new(ctx.clone(), |level: String, text: String| {
        if level == "warn" || level == "error" {
            crate::output::complain(&text);
        } else {
            crate::output::say(&text);
        }
    })?;

    globals.set("__bayCall", call)?;
    globals.set("__bayNextEvent", next_event)?;
    globals.set("__bayLog", log)?;
    globals.set("__bayHome", home)?;
    globals.set("__bayFilename", filename)?;
    ctx.eval_with_options::<(), _>(
        format!(
            "globalThis.__bayEndpoint = {endpoint};\nglobalThis.__bayRoot = {};",
            match &root {
                Some(root) => serde_json::to_string(root).unwrap_or_else(|_| "null".to_owned()),
                None => "null".to_owned(),
            }
        ),
        sloppy(),
    )?;

    runtime::install(ctx)?;
    ctx.eval_with_options::<(), _>(include_str!("prelude.js"), sloppy())?;

    Ok(())
}

async fn host_call(bridge: &Bridge, op: &str, arg: &str) -> String {
    let parsed: Value = if arg.is_empty() {
        json!({})
    } else {
        serde_json::from_str(arg).unwrap_or_else(|_| json!({}))
    };

    match op {
        "connect" => {
            let ws = parsed.get("ws").and_then(Value::as_str).unwrap_or_default();

            match bridge.cdp.open(ws, 10_000).await {
                Ok(()) => ok(json!(null)),
                Err(error) => failure("connect", &error),
            }
        }
        "send" => {
            let method = parsed
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
            let session = parsed.get("session").and_then(Value::as_str);
            let timeout = parsed
                .get("timeoutMs")
                .and_then(Value::as_f64)
                .unwrap_or(15_000.0) as u64;

            if let Err(error) = crate::guard::check_method(method) {
                return failure("forbidden", &error);
            }

            match bridge.cdp.send(method, &params, session, timeout).await {
                Ok(reply) => ok(reply),
                Err(CdpFailure::Lost) => failure("lost", "the connection closed"),
                Err(CdpFailure::Cdp(message)) => failure("cdp", &message),
            }
        }
        "activeTarget" => {
            let url = parsed
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let answer =
                tokio::time::timeout(Duration::from_secs(3), crate::http::get_json(url)).await;

            match answer {
                Ok(Ok(body)) if crate::util::is_record(&body) => {
                    let target = body.get("targetId");

                    match target {
                        Some(Value::Null) => ok(json!({"known": true, "targetId": null})),
                        Some(Value::String(id)) => ok(json!({"known": true, "targetId": id})),
                        _ => ok(json!({"known": false})),
                    }
                }
                _ => ok(json!({"known": false})),
            }
        }
        "sleep" => {
            let ms = parsed.get("ms").and_then(Value::as_f64).unwrap_or(0.0);

            if ms > 0.0 {
                crate::util::sleep(ms as u64).await;
            }

            ok(json!(null))
        }
        "mkdirp" => {
            let path = parsed
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();

            match std::fs::create_dir_all(path) {
                Ok(()) => ok(json!(null)),
                Err(error) => failure("io", &error.to_string()),
            }
        }
        "writeFile" => {
            let path = parsed
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let data = parsed
                .get("base64")
                .and_then(Value::as_str)
                .unwrap_or_default();

            match base64::engine::general_purpose::STANDARD.decode(data) {
                Ok(bytes) => match std::fs::write(path, bytes) {
                    Ok(()) => ok(json!(null)),
                    Err(error) => failure("io", &error.to_string()),
                },
                Err(error) => failure("io", &error.to_string()),
            }
        }
        "pinned" => {
            let root = parsed.get("root").and_then(Value::as_str);

            match crate::browsing::pinned(root.map(PathBuf::from)).await {
                Ok(rows) => ok(rows),
                Err(error) => failure("browsing", &error),
            }
        }
        "history" => {
            let root = parsed.get("root").and_then(Value::as_str);
            let options = parsed.get("options").cloned().unwrap_or_else(|| json!({}));

            let root = root.map(PathBuf::from);
            match tokio::task::spawn_blocking(move || crate::browsing::history(root, &options))
                .await
            {
                Ok(Ok(rows)) => ok(rows),
                Ok(Err(error)) => failure("browsing", &error),
                Err(error) => failure("browsing", &error.to_string()),
            }
        }
        other => failure("internal", &format!("unknown host operation: {other}")),
    }
}

fn ok(value: Value) -> String {
    json!({"ok": true, "value": value}).to_string()
}

fn failure(kind: &str, message: &str) -> String {
    json!({"ok": false, "kind": kind, "error": message}).to_string()
}
