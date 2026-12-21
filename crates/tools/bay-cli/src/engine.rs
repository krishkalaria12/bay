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
use serde::Deserialize;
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

/// Runs the code and gives back its value. The connection belongs to the run and is closed however it ends.
pub async fn run(source: &str, options: ExecOptions) -> Result<RunValue, ExecFailure> {
    let prepared = crate::transform::prepare(source, &options.filename)
        .map_err(|e| ExecFailure::Syntax(e.0))?;
    let script = run_script(&prepared, &options.filename);
    let runtime = AsyncRuntime::new().map_err(|e| ExecFailure::Internal(e.to_string()))?;
    let timeout = options.timeout_seconds;
    let deadline = timeout
        .map(|seconds| {
            Duration::try_from_secs_f64(seconds)
                .ok()
                .and_then(|d| Instant::now().checked_add(d))
                .ok_or_else(|| ExecFailure::Internal("invalid timeout".to_owned()))
        })
        .transpose()?;
    let interrupt = runtime::Interrupt::new().map_err(ExecFailure::Internal)?;
    runtime
        .set_interrupt_handler(Some(Box::new(bay_script_engine::interrupt_handler(
            interrupt.flag.clone(),
            deadline,
        ))))
        .await;
    let interrupt_event = interrupt.event.clone();
    let context = AsyncContext::full(&runtime)
        .await
        .map_err(|e| ExecFailure::Internal(e.to_string()))?;
    let cdp = Cdp::new();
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
            install(
                &ctx,
                cdp_for_run.clone(),
                endpoint,
                root,
                options.filename.clone(),
                home,
            )
            .map_err(|e| describe(&ctx, e))?;
            let promise: Promise = ctx
                .eval_with_options(script, sloppy())
                .map_err(|e| describe(&ctx, e))?;
            let future = promise.into_future::<String>();
            let closed = cdp_for_run.closed();
            let sleep = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(future, closed, sleep);
            let selected = tokio::select! {
                value = &mut future => Selected::Done(value?),
                () = &mut closed => Selected::Closed,
                () = &mut sleep => Selected::Timeout(timeout.unwrap_or_default()),
                () = interrupt_event.notified() => Selected::Interrupted,
            };
            Ok::<_, rquickjs::Error>(selected)
        })
        .await;

    let interrupted = interrupt.flag.load(std::sync::atomic::Ordering::SeqCst);
    let expired = deadline.is_some_and(|d| Instant::now() >= d);
    runtime.set_interrupt_handler(None).await;
    cdp.close().await;
    if interrupted {
        return Err(ExecFailure::Interrupted);
    }
    if expired {
        return Err(ExecFailure::Timeout(timeout.unwrap_or_default()));
    }

    let selected = outcome
        .map_err(|e| ExecFailure::Internal(e.to_string()))?
        .map_err(|e| ExecFailure::Internal(e.to_string()))?;

    match selected {
        Selected::Done(value) => interpret(&value),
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

/// The JavaScript exception behind a QuickJS failure, so the message says what actually went wrong.
fn describe(ctx: &rquickjs::Ctx<'_>, error: rquickjs::Error) -> rquickjs::Error {
    if !matches!(error, rquickjs::Error::Exception) {
        return error;
    }
    let caught = ctx.catch();
    let text = caught
        .as_object()
        .and_then(|obj| {
            obj.get::<_, String>("stack")
                .ok()
                .filter(|t| !t.is_empty())
                .or_else(|| obj.get::<_, String>("message").ok())
        })
        .or_else(|| caught.as_string().and_then(|t| t.to_string().ok()))
        .unwrap_or_else(|| "the JavaScript raised".to_owned());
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
      stack: String((error && error.stack) || error),
      endpoint: error instanceof EndpointError,
      forbidden: error instanceof ForbiddenCommand,
    }});
  }}
}})()
//# sourceURL={source_url}
"#
    )
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    ok: bool,
    text: Option<String>,
    json: Option<String>,
    message: Option<String>,
    #[serde(default)]
    stack: String,
    #[serde(default)]
    endpoint: bool,
    #[serde(default)]
    forbidden: bool,
}

fn interpret(raw: &str) -> Result<RunValue, ExecFailure> {
    let env: Envelope =
        serde_json::from_str(raw).map_err(|e| ExecFailure::Internal(e.to_string()))?;
    if env.ok {
        return Ok(RunValue {
            text: env.text,
            json: env.json,
        });
    }
    let message = env.message.unwrap_or_else(|| "the run failed".to_owned());
    if env.endpoint {
        return Err(ExecFailure::Endpoint(message));
    }
    if env.forbidden || env.stack.is_empty() {
        return Err(ExecFailure::User(message));
    }
    Err(ExecFailure::User(env.stack))
}

fn install(
    ctx: &rquickjs::Ctx<'_>,
    cdp: Cdp,
    endpoint: Value,
    root: Option<String>,
    filename: String,
    home: String,
) -> Result<(), rquickjs::Error> {
    let globals = ctx.globals();
    let call_cdp = cdp.clone();
    globals.set(
        "__bayCall",
        Function::new(
            ctx.clone(),
            Async(move |op: String, arg: String| {
                let cdp = call_cdp.clone();
                async move { host_call(&cdp, &op, &arg).await }
            }),
        )?,
    )?;
    globals.set(
        "__bayNextEvent",
        Function::new(
            ctx.clone(),
            Async(move || {
                let cdp = cdp.clone();
                async move { cdp.next_event().await.to_string() }
            }),
        )?,
    )?;
    globals.set(
        "__bayLog",
        Function::new(ctx.clone(), |level: String, text: String| {
            if matches!(level.as_str(), "warn" | "error") {
                crate::output::complain(&text);
            } else {
                crate::output::say(&text);
            }
        })?,
    )?;
    globals.set("__bayHome", home)?;
    globals.set("__bayFilename", filename)?;
    let root_json = root
        .as_deref()
        .and_then(|r| serde_json::to_string(r).ok())
        .unwrap_or_else(|| "null".to_owned());
    ctx.eval_with_options::<(), _>(
        format!("globalThis.__bayEndpoint = {endpoint};\nglobalThis.__bayRoot = {root_json};"),
        sloppy(),
    )?;
    runtime::install(ctx)?;
    ctx.eval_with_options::<(), _>(include_str!("prelude.js"), sloppy())
}

async fn host_call(cdp: &Cdp, op: &str, arg: &str) -> String {
    let parsed: Value = serde_json::from_str(arg).unwrap_or_else(|_| json!({}));
    let str_of = |key: &str| parsed[key].as_str().unwrap_or_default();

    match op {
        "connect" => result_of(
            cdp.open(str_of("ws"), 10_000).await.map(|()| Value::Null),
            "connect",
        ),
        "send" => {
            let method = str_of("method");
            if let Err(error) = crate::guard::check_method(method) {
                return failure("forbidden", &error);
            }
            let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
            let session = parsed["session"].as_str();
            let timeout = parsed["timeoutMs"].as_f64().unwrap_or(15_000.0) as u64;
            match cdp.send(method, &params, session, timeout).await {
                Ok(reply) => ok(reply),
                Err(CdpFailure::Lost) => failure("lost", "the connection closed"),
                Err(CdpFailure::Cdp(msg)) => failure("cdp", &msg),
            }
        }
        "activeTarget" => {
            let answer =
                tokio::time::timeout(Duration::from_secs(3), crate::http::get_json(str_of("url")))
                    .await;
            match answer {
                Ok(Ok(body)) if crate::util::is_record(&body) => match body.get("targetId") {
                    Some(Value::Null) => ok(json!({"known": true, "targetId": null})),
                    Some(Value::String(id)) => ok(json!({"known": true, "targetId": id})),
                    _ => ok(json!({"known": false})),
                },
                _ => ok(json!({"known": false})),
            }
        }
        "sleep" => {
            let ms = parsed["ms"].as_f64().unwrap_or(0.0);
            if ms > 0.0 {
                crate::util::sleep(ms as u64).await;
            }
            ok(Value::Null)
        }
        "mkdirp" => result_of(
            std::fs::create_dir_all(str_of("path"))
                .map(|()| Value::Null)
                .map_err(|e| e.to_string()),
            "io",
        ),
        "writeFile" => result_of(
            base64::engine::general_purpose::STANDARD
                .decode(str_of("base64"))
                .map_err(|e| e.to_string())
                .and_then(|bytes| std::fs::write(str_of("path"), bytes).map_err(|e| e.to_string()))
                .map(|()| Value::Null),
            "io",
        ),
        "pinned" => result_of(
            crate::browsing::pinned(parsed["root"].as_str().map(PathBuf::from)),
            "browsing",
        ),
        "history" => {
            let options = parsed.get("options").cloned().unwrap_or_else(|| json!({}));
            result_of(
                crate::browsing::history(parsed["root"].as_str().map(PathBuf::from), &options),
                "browsing",
            )
        }
        other => failure("internal", &format!("unknown host operation: {other}")),
    }
}

fn result_of(res: Result<Value, String>, kind: &str) -> String {
    match res {
        Ok(value) => ok(value),
        Err(error) => failure(kind, &error),
    }
}

fn ok(value: Value) -> String {
    json!({"ok": true, "value": value}).to_string()
}

fn failure(kind: &str, message: &str) -> String {
    json!({"ok": false, "kind": kind, "error": message}).to_string()
}
