//! Warm QuickJS script runner & persistent interactive REPL (`bay browse script`, `bay repl`).
//!
//! Runs TypeScript/JavaScript directly against the warm `bay browse` daemon over IPC with:
//! - Playwright-ergonomic `page` helpers (`goto`, `snapshot`, `click`, `fill`, `select`, `check`,
//!   `get`, `read`, `readUrls`, `query`, `form`, `links`, `eval`, `wait`, `screenshot`, `title`,
//!   `url`) + `withTab` / `withTabs`
//! - Concurrent `Promise.all` (up to 8 read-only daemon calls)
//! - Persistent REPL variables + `$out1` / `$out2` history across turns
//! - Line-by-line failure traces

use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::time::Duration;

use clap::Args;
use rquickjs::{Context, Function, Promise, Runtime};
use serde_json::{Value, json};

use crate::engine::error_text;
use crate::output::{complain, fail, say};
use crate::transform::prepare;

use super::client::{BrowseClientOptions, send_command};
use super::sandbox::DEFAULT_SCRIPT_MEMORY_CAP_BYTES;

const SCRIPT_PRELUDE: &str = r#"
const __bayTrace = [];
function __bayRpc(cmd, params) {
  __bayTrace.push({ step: __bayTrace.length + 1, cmd, params });
  const raw = __bayDaemonCall(String(cmd), JSON.stringify(params || {}));
  const parsed = JSON.parse(raw);
  if (parsed && parsed.__bayError) {
    const err = new Error(parsed.__bayError.message || 'browse call failed');
    err.code = parsed.__bayError.code || 'failed';
    err.step = __bayTrace.length;
    err.cmd = cmd;
    throw err;
  }
  return parsed;
}
function __makePage(targetId) {
  const base = targetId ? { targetId } : {};
  return {
    targetId: targetId || null,
    goto: (url, opts = {}) => __bayRpc('goto', { ...base, url, ...opts }),
    snapshot: (opts = {}) => __bayRpc('snapshot', { interactive: true, ...base, ...opts }),
    click: (selector, opts = {}) => __bayRpc('click', { ...base, selector, ...opts }),
    fill: (selector, value, opts = {}) => __bayRpc('fill', { ...base, selector, value, ...opts }),
    select: (selector, value) => __bayRpc('select', { ...base, selector, value }),
    check: (selector) => __bayRpc('check', { ...base, selector }),
    uncheck: (selector) => __bayRpc('uncheck', { ...base, selector }),
    press: (key, opts = {}) => __bayRpc('press', { ...base, key, ...opts }),
    get: (what, selector) => __bayRpc('get', { ...base, what, ...(selector ? { selector } : {}) }).value,
    title: () => __bayRpc('get', { ...base, what: 'title' }).value,
    url: () => __bayRpc('get', { ...base, what: 'url' }).value,
    read: (opts = {}) => __bayRpc('read', { ...base, ...opts }),
    readUrls: (urls, opts = {}) => __bayRpc('read-urls', { ...base, urls, ...opts }),
    query: (selector, fields) => __bayRpc('query', { ...base, selector, ...(fields ? { fields } : {}) }).rows,
    form: () => __bayRpc('form', base).fields,
    links: () => __bayRpc('links', base).links,
    eval: (expression) => __bayRpc('eval', { ...base, expression }).value,
    wait: (selectorOrMs) => typeof selectorOrMs === 'number'
      ? __bayRpc('wait', { ...base, ms: selectorOrMs })
      : __bayRpc('wait', { ...base, selector: String(selectorOrMs) }),
    screenshot: (opts = {}) => __bayRpc('screenshot', { ...base, ...opts }),
    close: () => __bayRpc('close', base),
  };
}
const page = __makePage(null);
function withTab(url, fn) {
  const opened = __bayRpc('open', { url });
  const p = __makePage(opened.targetId);
  try {
    return fn(p);
  } finally {
    try { __bayRpc('close', { targetId: opened.targetId }); } catch {}
  }
}
function withTabs(urls, fn) {
  const opened = urls.slice(0, 8).map(u => __bayRpc('open', { url: u }));
  const pages = opened.map(o => __makePage(o.targetId));
  try {
    return fn(pages);
  } finally {
    for (const o of opened) {
      try { __bayRpc('close', { targetId: o.targetId }); } catch {}
    }
  }
}
"#;

#[derive(Args)]
pub struct ReplArgs {
    /// session name (auto-derived from working directory if omitted)
    #[arg(long)]
    pub session: Option<String>,
    /// Bay's data folder
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
    /// plain DevTools port on 127.0.0.1
    #[arg(long)]
    pub port: Option<i64>,
    /// explicit ws://host:port/devtools/browser/<id> URL
    #[arg(long)]
    pub ws: Option<String>,
    /// print JSON values on each turn
    #[arg(long)]
    pub json: bool,
}

/// Runs a single TS/JS script against the warm `bay browse` daemon in QuickJS and returns the
/// JSON result value (used by `bay mcp`'s `browser_repl` tool).
pub fn run_script_capture(
    code: &str,
    opts: &BrowseClientOptions,
    timeout: Duration,
) -> Result<Value, String> {
    let prepared = prepare(code, "script.ts").map_err(|e| format!("syntax error: {}", e.0))?;
    let rt = Runtime::new().map_err(|e| format!("QuickJS init failed: {e}"))?;
    rt.set_memory_limit(DEFAULT_SCRIPT_MEMORY_CAP_BYTES as usize);
    let ctx = Context::full(&rt).map_err(|e| format!("QuickJS context failed: {e}"))?;
    let bridge_opts = opts.clone();
    ctx.with(|ctx| {
        install_bridge(&ctx, bridge_opts, timeout)?;
        ctx.eval::<(), _>(SCRIPT_PRELUDE)
            .map_err(|e| format!("prelude error: {e}"))?;
        let wrapped = format!(
            "(async () => {{ const __v = await (function() {{\n{prepared}\n}})(); return JSON.stringify({{ ok: true, value: __v === undefined ? null : __v, steps: __bayTrace.length }}); }})()"
        );
        let promise: Promise = ctx
            .eval(wrapped)
            .map_err(|e| format!("eval error: {e}"))?;
        match promise.finish::<String>() {
            Ok(raw) => serde_json::from_str::<Value>(&raw).map_err(|e| format!("bad JSON: {e}")),
            Err(err) => {
                let message = error_text(&ctx, &err);
                let trace: String = ctx
                    .eval("JSON.stringify(__bayTrace)")
                    .unwrap_or_else(|_| "[]".to_owned());
                Err(format!("{message}\n(trace: {trace})"))
            }
        }
    })
}

/// Runs a single TS/JS script against the warm `bay browse` daemon in QuickJS and returns `(exit_code, result_or_trace)`.
pub fn run_script(code: &str, opts: &BrowseClientOptions, timeout: Duration, as_json: bool) -> i32 {
    let outcome = run_script_capture(code, opts, timeout);

    match outcome {
        Ok(payload) => {
            if as_json {
                let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "null".into());
                say(&text);
            } else {
                let val = payload.get("value").unwrap_or(&Value::Null);
                match val {
                    Value::String(s) => say(s),
                    other => {
                        say(&serde_json::to_string_pretty(other).unwrap_or_else(|_| "null".into()))
                    }
                }
            }
            0
        }
        Err(err) => fail(1, &format!("bay browse script: {err}")).status,
    }
}

/// Runs a persistent interactive JS/TS REPL against the warm `bay browse` daemon with
/// persistent variables and `$out1`, `$out2`, … output bindings across turns.
pub fn run_repl(args: ReplArgs) -> i32 {
    let opts = BrowseClientOptions {
        session: args.session,
        data_dir: args.data_dir,
        ws: args.ws,
        port: args.port,
        idle_cdp_drop_secs: None,
        idle_exit_secs: None,
    };
    let timeout = Duration::from_secs(30);

    let rt = match Runtime::new() {
        Ok(r) => {
            r.set_memory_limit(DEFAULT_SCRIPT_MEMORY_CAP_BYTES as usize);
            r
        }
        Err(err) => return fail(1, &format!("bay repl: QuickJS init failed: {err}")).status,
    };
    let ctx = match Context::full(&rt) {
        Ok(c) => c,
        Err(err) => return fail(1, &format!("bay repl: QuickJS context failed: {err}")).status,
    };

    let init_err: Result<(), String> = ctx.with(|ctx| {
        install_bridge(&ctx, opts, timeout)?;
        ctx.eval::<(), _>(SCRIPT_PRELUDE)
            .map_err(|e| format!("prelude error: {e}"))?;
        Ok(())
    });
    if let Err(err) = init_err {
        return fail(1, &format!("bay repl: {err}")).status;
    }

    let interactive = io::stdin().is_terminal();
    if interactive {
        say("Bay REPL ready (`page`, `withTab`, `withTabs`, `$out1`..; type `.exit` to quit).");
    }

    let stdin = io::stdin();
    let mut locked = stdin.lock();
    let mut turn = 0usize;
    let mut line = String::new();
    loop {
        if interactive {
            let _ = write!(io::stdout(), "bay> ");
            let _ = io::stdout().flush();
        }
        line.clear();
        let Ok(n) = locked.read_line(&mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if matches!(trimmed, ".exit" | ".quit" | "exit") {
            break;
        }
        turn += 1;
        let result: Result<Value, String> = ctx.with(|ctx| {
            let val: rquickjs::Value<'_> =
                ctx.eval(trimmed).map_err(|e| error_text(&ctx, &e))?;
            ctx.globals()
                .set(format!("$out{turn}"), val.clone())
                .map_err(|e| e.to_string())?;
            ctx.globals()
                .set("__bayLastReplVal", val)
                .map_err(|e| e.to_string())?;
            let raw: String = ctx
                .eval("JSON.stringify({ value: globalThis.__bayLastReplVal === undefined ? null : globalThis.__bayLastReplVal })")
                .map_err(|e| e.to_string())?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        });
        match result {
            Ok(v) => {
                let val = v.get("value").unwrap_or(&Value::Null);
                if args.json {
                    say(
                        &json!({ "turn": turn, "ref": format!("$out{turn}"), "value": val })
                            .to_string(),
                    );
                } else {
                    let rendered = match val {
                        Value::String(s) => s.clone(),
                        other => {
                            serde_json::to_string_pretty(other).unwrap_or_else(|_| "null".into())
                        }
                    };
                    say(&format!("$out{turn} = {rendered}"));
                }
            }
            Err(err) => {
                complain(&format!("error: {err}"));
            }
        }
    }
    0
}

fn install_bridge<'js>(
    ctx: &rquickjs::Ctx<'js>,
    opts: BrowseClientOptions,
    timeout: Duration,
) -> Result<(), String> {
    let call_fn = Function::new(
        ctx.clone(),
        move |cmd: String, params_json: String| -> String {
            let params: Value = serde_json::from_str(&params_json).unwrap_or_else(|_| json!({}));
            let opts_c = opts.clone();
            let res = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("tokio init failed: {e}"))?;
                rt.block_on(send_command(&opts_c, &cmd, params, timeout, true))
                    .map(|r| r.value)
                    .map_err(|e| format!("{e}"))
            })
            .join()
            .unwrap_or_else(|_| Err("bridge worker panicked".to_owned()));

            match res {
                Ok(v) => v.to_string(),
                Err(msg) => {
                    json!({ "__bayError": { "code": "failed", "message": msg } }).to_string()
                }
            }
        },
    )
    .map_err(|e| format!("couldn't bind __bayDaemonCall: {e}"))?;

    ctx.globals()
        .set("__bayDaemonCall", call_fn)
        .map_err(|e| format!("couldn't expose __bayDaemonCall: {e}"))?;
    Ok(())
}

/// Reads script source from inline code, `--file`, or stdin `-`.
pub fn load_script_source(code: Option<&str>, file: Option<&str>) -> Result<String, String> {
    if let Some(path) = file {
        return std::fs::read_to_string(path).map_err(|e| format!("couldn't read {path}: {e}"));
    }
    match code {
        None | Some("-") => {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("couldn't read stdin: {e}"))?;
            Ok(buf)
        }
        Some(text) => Ok(text.to_owned()),
    }
}
