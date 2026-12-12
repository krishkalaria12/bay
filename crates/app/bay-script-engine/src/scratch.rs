//! One module per process. No module resolver, filesystem, browser bridge or timers.
use rquickjs::{Context, Function, Module, Runtime};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

pub const MAX_SOURCE: usize = 1024 * 1024;
pub const MAX_REPLY: usize = 128 * 1024;
const HEAP: usize = 16 * 1024 * 1024;
const TURN: Duration = Duration::from_millis(250);

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Report {
    pub logs: Vec<String>,
    pub truncated: bool,
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub heap_bytes: i64,
}

pub fn evaluate(source: Vec<u8>, cancelled: Arc<AtomicBool>) -> Result<Report, rquickjs::Error> {
    if source.len() > MAX_SOURCE {
        return Ok(Report {
            error: Some("entry exceeds 1 MiB".into()),
            ..Report::default()
        });
    }
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(HEAP);
    runtime.set_max_stack_size(512 * 1024);
    let context = Context::full(&runtime)?;
    let rejected = Rc::new(Cell::new(0usize));
    let pending = rejected.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        let count = pending.get();
        pending.set(if handled {
            count.saturating_sub(1)
        } else {
            count + 1
        });
    })));
    let start = Instant::now();
    let deadline = start + TURN;
    runtime.set_interrupt_handler(Some(Box::new(super::interrupt_handler(
        cancelled.clone(),
        Some(deadline),
    ))));
    let report = Rc::new(RefCell::new(Report::default()));
    let sink = report.clone();
    let result = context.with(|ctx| -> Result<(), String> {
        let log = Function::new(ctx.clone(), move |line: String| {
            let mut report = sink.borrow_mut();
            if report.logs.len() >= 32 || line.len() > 512 {
                report.truncated = true;
            } else {
                report.logs.push(line);
            }
        })
        .map_err(|e| e.to_string())?;
        ctx.globals().set("__log", log).map_err(|e| e.to_string())?;
        ctx.eval::<(), _>(
            r#"
          ((write) => {
            delete globalThis.__log;
            const log = (...args) => write(args.map(String).join(" "));
            globalThis.console = Object.freeze({log, info: log, warn: log, error: log});
          })(__log);
        "#,
        )
        .map_err(|e| e.to_string())?;
        Module::evaluate(ctx.clone(), "main.js", source)
            .and_then(|promise| promise.finish::<()>())
            .map_err(|err| match err {
                rquickjs::Error::WouldBlock => "unresolved top-level await".into(),
                rquickjs::Error::Exception => {
                    let value = ctx.catch();
                    let message = value
                        .as_exception()
                        .and_then(|e| e.message())
                        .or_else(|| value.as_string().and_then(|s| s.to_string().ok()))
                        .unwrap_or_else(|| "JavaScript exception".into());
                    message.chars().take(512).collect()
                }
                other => other.to_string(),
            })?;
        ctx.drain_jobs()
            .map_err(|_| "failed JavaScript job".to_owned())
    });
    let mut report = report.take();
    report.elapsed_ms = start.elapsed().as_millis() as u64;
    report.heap_bytes = runtime.memory_usage().memory_used_size;
    report.error = if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
        Some("cancelled".into())
    } else if Instant::now() >= deadline {
        Some("execution deadline exceeded".into())
    } else {
        result
            .err()
            .or_else(|| (rejected.get() > 0).then(|| "unhandled promise rejection".into()))
    };
    Ok(report)
}
