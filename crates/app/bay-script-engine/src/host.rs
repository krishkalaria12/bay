//! One process per plugin generation, one request at a time. Reads block while idle.
//! A native call exchanges exactly one reply before JavaScript resumes. The supervisor
//! owns cancellation and a wall-clock timeout, including time blocked on the pipes.
use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rquickjs::promise::{PromiseHookType, PromiseState};
use rquickjs::{Context, Ctx, Function, Module, Persistent, Promise, Runtime};
use serde_json::{Value, json};

use crate::scratch::MAX_SOURCE;

const MAX_START: usize = 6 * MAX_SOURCE + 64 * 1024;
const MAX_INPUT: usize = 1024 * 1024;
const MAX_OUTPUT: usize = 256 * 1024;
const MAX_CALLS: usize = 64;
const TURN: Duration = Duration::from_millis(250);

#[cfg(target_os = "macos")]
mod sandbox;
#[cfg(target_os = "linux")]
mod sandbox_linux;
#[cfg(target_os = "linux")]
use sandbox_linux as sandbox;
#[cfg(windows)]
pub mod windows;

/// Runs the child protocol until EOF, a fatal transport error, or a poisoned generation.
///
/// # Safety
/// Call only at startup of a dedicated child, before threads or
/// owned handles other than stdio. The sandbox closes inherited descriptors.
pub unsafe fn serve() -> io::Result<()> {
    // SAFETY: the caller guarantees exclusive ownership of inherited descriptors.
    unsafe { serve_child(false) }
}

/// Scratch turns use the desktop bridge and execution limits, returning a
/// cumulative CLI report after loading and after each simulated picker event.
///
/// # Safety
/// Call only at startup of a dedicated child, before threads or
/// owned handles other than stdio. The sandbox closes inherited descriptors.
pub unsafe fn serve_scratch() -> io::Result<()> {
    // SAFETY: the caller guarantees exclusive ownership of inherited descriptors.
    unsafe { serve_child(true) }
}

unsafe fn serve_child(scratch: bool) -> io::Result<()> {
    // Apply once in the dedicated child, before reading even the start frame.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    // SAFETY: the process startup requirements are passed through from the entry points.
    unsafe {
        sandbox::enter()?
    };
    #[cfg(windows)]
    windows::verify()?;
    run(BufReader::new(io::stdin()), io::stdout(), scratch)
}

fn read_frame(input: &mut impl BufRead, limit: usize) -> io::Result<Option<Value>> {
    let mut line = Vec::new();
    if input.take(limit as u64 + 1).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.pop() != Some(b'\n') {
        return Err(io::Error::other("oversized or incomplete plugin frame"));
    }
    Ok(Some(serde_json::from_slice(&line)?))
}

fn write_frame(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    output.write_all(bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}

struct Bridge<R, W> {
    input: R,
    output: W,
    calls: usize,
    failed: bool,
    logs: Vec<String>,
    truncated: bool,
    deadline: Rc<Cell<Instant>>,
}

impl<R: BufRead, W: Write> Bridge<R, W> {
    fn exchange(&mut self, method: String, args: String) -> io::Result<String> {
        if self.failed {
            return Err(io::Error::other("plugin turn is closed"));
        }
        if Instant::now() >= self.deadline.get() {
            return Ok(r#"{"error":"execution deadline exceeded"}"#.into());
        }
        if self.calls >= MAX_CALLS {
            return Ok(r#"{"error":"plugin call limit exceeded"}"#.into());
        }
        self.calls += 1;
        if args.len() > MAX_OUTPUT || method.len() > 128 {
            return Ok(r#"{"error":"plugin request too large"}"#.into());
        }
        let Ok(args) = serde_json::from_str::<Value>(&args) else {
            return Ok(r#"{"error":"invalid plugin arguments"}"#.into());
        };
        let request = serde_json::to_vec(&json!({"call":method,"args":args}))?;
        if request.len() > MAX_OUTPUT {
            return Ok(r#"{"error":"plugin request too large"}"#.into());
        }
        let waiting = Instant::now();
        write_frame(&mut self.output, &request)?;
        let frame = read_frame(&mut self.input, MAX_INPUT)?
            .ok_or_else(|| io::Error::other("missing plugin reply"))?;
        // Host calls (storage, workers, network, scratch files) can block on the parent
        // for longer than TURN. The supervisor still caps the entire turn, including
        // these waits, with its own wall-clock deadline.
        self.deadline.set(self.deadline.get() + waiting.elapsed());
        if !frame.as_object().is_some_and(|o| {
            o.len() == 1 && (o.contains_key("ok") || o.get("error").is_some_and(Value::is_string))
        }) {
            return Err(io::Error::other("invalid plugin reply"));
        }
        Ok(frame.to_string())
    }
}

fn js_error(
    ctx: &Ctx<'_>,
    error: rquickjs::Error,
    location: Option<&mut Option<(u32, u32)>>,
) -> String {
    if !error.is_exception() {
        return error.to_string();
    }
    let thrown = ctx.catch();
    if let Some(location) = location
        && let Some(stack) = thrown.as_exception().and_then(|e| e.stack())
    {
        // Keep only the first plugin frame. Never forward the bootstrap stack.
        *location = stack.lines().find_map(|line| {
            let (_, coordinates) = line.split_once("main.js:")?;
            let mut fields = coordinates.split(|c: char| !c.is_ascii_digit());
            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
        });
    }
    let text = thrown
        .as_exception()
        .and_then(|e| e.message())
        .or_else(|| thrown.as_string().and_then(|s| s.to_string().ok()))
        .unwrap_or_else(|| "JavaScript exception".into());
    text.chars().take(512).collect()
}

fn run(
    input: impl BufRead + 'static,
    output: impl Write + 'static,
    scratch: bool,
) -> io::Result<()> {
    let deadline = Rc::new(Cell::new(Instant::now()));
    let bridge = Rc::new(RefCell::new(Bridge {
        input,
        output,
        calls: 0,
        failed: false,
        logs: Vec::new(),
        truncated: false,
        deadline: deadline.clone(),
    }));
    let setup_error = |error: rquickjs::Error| io::Error::other(error.to_string());
    let runtime = Runtime::new().map_err(setup_error)?;
    runtime.set_memory_limit(16 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let context = Context::full(&runtime).map_err(setup_error)?;
    let pending = Rc::new(Cell::new(0usize));
    let rejected = pending.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        let n = rejected.get();
        rejected.set(if handled { n.saturating_sub(1) } else { n + 1 });
    })));
    let dispatch = context
        .with(|ctx| -> rquickjs::Result<_> {
            let requests = bridge.clone();
            let exchange = Function::new(ctx.clone(), move |method: String, args: String| {
                let mut channel = requests.borrow_mut();
                channel.exchange(method, args).unwrap_or_else(|_| {
                    channel.failed = true;
                    r#"{"error":"host transport closed"}"#.to_string()
                })
            })?;
            let sink = bridge.clone();
            let write = Function::new(ctx.clone(), move |message: String| {
                let mut channel = sink.borrow_mut();
                if channel.logs.len() < 32 && message.len() <= 512 {
                    channel.logs.push(message);
                } else {
                    channel.truncated = true;
                }
            })?;
            let bootstrap = ctx.eval::<Function, _>(include_str!("host.js"))?;
            let dispatch: Function = bootstrap.call((exchange, write))?;
            Ok(Persistent::save(&ctx, dispatch))
        })
        .map_err(setup_error)?;

    let mut starting = true;
    let mut elapsed = Duration::ZERO;
    loop {
        let limit = if starting { MAX_START } else { MAX_INPUT };
        let Some(mut turn) = read_frame(&mut bridge.borrow_mut().input, limit)? else {
            return Ok(());
        };
        if turn["kind"].as_str().is_none() || (turn["kind"] == "start") != starting {
            return Err(io::Error::other("invalid plugin turn"));
        }
        let started = Instant::now();
        deadline.set(started + TURN);
        bridge.borrow_mut().calls = 0;
        let interrupt = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= interrupt.get())));
        // A dormant continuation could otherwise be resumed under a later user gesture.
        // Retain a bounded set until the job queue drains, including promises detached
        // from the return value. Never carry a pending promise into another invocation.
        const MAX_PROMISES: usize = 4096;
        let promises = Rc::new(RefCell::new(Vec::new()));
        let created = promises.clone();
        runtime.set_promise_hook(Some(Box::new(move |ctx, event, value, _| {
            if matches!(event, PromiseHookType::Init) {
                let mut list = created.borrow_mut();
                if list.len() <= MAX_PROMISES {
                    list.push(Persistent::save(&ctx, value));
                }
            }
        })));
        let mut fatal = false;
        let mut location = None;
        let result = context.with(|ctx| -> Result<Value, String> {
            let promise = if starting {
                let Value::String(source) = turn["source"].take() else {
                    return Err("missing plugin source".into());
                };
                if source.len() > MAX_SOURCE {
                    return Err("plugin entry exceeds 1 MiB".into());
                }
                Module::evaluate(ctx.clone(), "main.js", source)
            } else {
                dispatch
                    .clone()
                    .restore(&ctx)
                    .and_then(|f| f.call::<_, Promise>((turn.to_string(),)))
            }
            .map_err(|e| {
                // A failed dispatch can leave jobs queued without a completion promise.
                fatal = true;
                js_error(&ctx, e, scratch.then_some(&mut location))
            })?;
            let result = if starting {
                promise.finish::<()>().map(|()| "null".to_owned())
            } else {
                promise.finish::<String>()
            };
            let result = result.map_err(|e| {
                if matches!(e, rquickjs::Error::WouldBlock) {
                    fatal = true;
                    "unresolved plugin promise".into()
                } else {
                    js_error(&ctx, e, scratch.then_some(&mut location))
                }
            });
            // Drain even after a thrown handler. Queued jobs must not run under the next
            // invocation's authority.
            if ctx.drain_jobs().is_err() {
                fatal = true;
                return Err("failed plugin job".into());
            }
            let result = result?;
            if result.len() > MAX_OUTPUT {
                return Err("plugin result too large".into());
            }
            serde_json::from_str(&result).map_err(|_| "invalid plugin result".into())
        });
        runtime.set_promise_hook(None);
        let unfinished = context.with(|ctx| {
            let mut list = promises.borrow_mut();
            list.len() > MAX_PROMISES
                || list.drain(..).any(|value| {
                    value.restore(&ctx).map_or(true, |v| {
                        v.as_promise()
                            .is_some_and(|p| matches!(p.state(), PromiseState::Pending))
                    })
                })
        });
        let result = if unfinished {
            fatal = true;
            result.and_then(|_| Err("unfinished or excessive asynchronous work".to_owned()))
        } else {
            result
        };
        runtime.set_interrupt_handler(None);
        let mut channel = bridge.borrow_mut();
        if channel.failed {
            return Err(io::Error::other("plugin transport closed"));
        }
        let (value, error) = if Instant::now() >= deadline.get() {
            fatal = true;
            (Value::Null, Some("execution deadline exceeded".to_owned()))
        } else if let Err(error) = result {
            (Value::Null, Some(error))
        } else if pending.get() > 0 {
            (Value::Null, Some("unhandled promise rejection".into()))
        } else {
            (result.unwrap_or_default(), None)
        };
        if scratch {
            elapsed += started.elapsed();
            let report = crate::scratch::Report {
                result: value,
                location,
                logs: channel.logs.clone(),
                truncated: channel.truncated,
                error,
                elapsed_ms: elapsed.as_millis() as u64,
                heap_bytes: runtime.memory_usage().memory_used_size,
            };
            write_frame(&mut channel.output, &serde_json::to_vec(&report)?)?;
            if fatal || report.error.is_some() {
                return Ok(());
            }
            starting = false;
            continue;
        }
        let mut reply = json!({"done":true,"result":value,"error":error,
            "logs":std::mem::take(&mut channel.logs),"heapBytes":runtime.memory_usage().memory_used_size});
        let mut encoded = serde_json::to_vec(&reply)?;
        if encoded.len() > MAX_OUTPUT {
            reply["result"] = Value::Null;
            reply["error"] = json!("plugin result too large");
            encoded = serde_json::to_vec(&reply)?;
        }
        write_frame(&mut channel.output, &encoded)?;
        if fatal || pending.get() > 0 || (starting && error.is_some()) {
            return Ok(());
        }
        starting = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Default, Clone)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn turns(source: &str, frames: &[Value]) -> Vec<Value> {
        let start = json!({"kind":"start","source":source});
        let mut input = Vec::new();
        for frame in std::iter::once(&start).chain(frames) {
            write_frame(&mut input, &serde_json::to_vec(frame).unwrap()).unwrap();
        }
        let sink = Sink::default();
        run(Cursor::new(input), sink.clone(), false).unwrap();
        let output = sink.0.borrow();
        serde_json::Deserializer::from_slice(&output)
            .into_iter::<Value>()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn maintains_module_state_and_resets_logs_between_invocations() {
        let replies = turns(
            r#"
            let n = 0;
            bay.commands.on("add", async amount => {
                console.log("previous", n);
                n += await Promise.resolve(amount);
                return n;
            });
        "#,
            &[
                json!({"kind":"command","id":"add","args":2}),
                json!({"kind":"command","id":"add","args":3}),
            ],
        );
        assert_eq!(replies[1]["result"], 2);
        assert_eq!(replies[2]["result"], 5);
        assert_eq!(replies[2]["logs"], json!(["previous 2"]));
        assert!(replies[2]["heapBytes"].as_i64().unwrap() > 0);
    }

    #[test]
    fn serializes_calls_and_propagates_denials_without_a_browser_bridge() {
        let replies = turns(
            r#"
            if (typeof process !== "undefined" || typeof require !== "undefined" || typeof fetch !== "undefined") throw Error("authority");
            bay.commands.on("test",async () => {
                const tab = await bay.browser.snapshot();
                try { await bay.page.control({tab: tab.id}); } catch (e) { return e.message; }
            });
        "#,
            &[
                json!({"kind":"command","id":"test"}),
                json!({"ok":{"id":7}}),
                json!({"error":"permission denied"}),
            ],
        );
        assert_eq!(replies[1], json!({"call":"browser.snapshot","args":{}}));
        assert_eq!(replies[2], json!({"call":"page.control","args":{"tab":7}}));
        assert_eq!(replies[3]["result"], "permission denied");
    }

    #[test]
    fn native_actions_stay_in_the_plugin_until_a_matching_view_event() {
        let replies = turns(
            r#"
            bay.commands.on("show", () => bay.ui.mount({
                slot: "right", mode: "append",
                view: bay.ui.element("column", null, [
                    bay.ui.element("input", { label: "Task", action: text => console.log(text) })
                ])
            }));
            "#,
            &[
                json!({"kind":"command","id":"show"}),
                json!({"ok":{"windowId":"a"}}),
                json!({"kind":"view","id":"v1","args":{"slot":"right","version":1,"windowId":"b","value":"elsewhere"}}),
                json!({"kind":"view","id":"v1","args":{"slot":"right","version":1,"windowId":"a","value":"read"}}),
            ],
        );
        assert_eq!(
            replies[1],
            json!({
                "call":"ui.mount",
                "args":{"version":1,"slot":"right","mode":"append","view":{
                    "type":"column","children":[{"type":"input","label":"Task","action":"v1"}]
                }}
            })
        );
        assert_eq!(replies[2]["result"], true);
        assert_eq!(replies[3]["logs"], json!([]));
        assert_eq!(replies[4]["logs"], json!(["read"]));
    }

    #[test]
    fn receives_subscriptions_settings_links_and_tools() {
        let replies = turns(
            r#"
            const off = bay.events.on("browser.changed", event => { console.log(event.cursor); off(); });
            bay.settings.onChange(data => console.log(data.enabled));
            bay.links.decide(({url}) => ({url}));
            bay.tools.register("count", async data => data.length);
            bay.commands.on("sync", () => bay.events.since("abc"));
        "#,
            &[
                json!({"ok":null}),
                json!({"ok":null}),
                json!({"ok":null}),
                json!({"kind":"event","event":{"name":"browser.changed","cursor":"abc"}}),
                json!({"kind":"event","event":{"name":"browser.changed","cursor":"def"}}),
                json!({"kind":"settings","settings":{"enabled":true}}),
                json!({"kind":"links","args":{"url":"https://example.com/"}}),
                json!({"kind":"tool","id":"count","args":[1,2]}),
                json!({"kind":"command","id":"sync"}),
                json!({"ok":{"cursor":"updated"}}),
            ],
        );
        assert_eq!(
            replies[0],
            json!({"call":"events.subscribe","args":{"name":"browser.changed"}})
        );
        assert_eq!(
            replies[1],
            json!({"call":"hooks.register","args":{"name":"links.decide"}})
        );
        assert_eq!(
            replies[2],
            json!({"call":"tools.register","args":{"name":"count"}})
        );
        assert_eq!(replies[4]["logs"], json!(["abc"]));
        assert_eq!(replies[5]["logs"], json!([]));
        assert_eq!(replies[6]["logs"], json!(["true"]));
        assert_eq!(replies[7]["result"]["url"], "https://example.com/");
        assert_eq!(replies[8]["result"], 2);
        assert_eq!(
            replies[9],
            json!({"call":"events.since","args":{"cursor":"abc"}})
        );
        assert_eq!(replies[10]["result"]["cursor"], "updated");
    }

    #[test]
    fn ordinary_handler_errors_do_not_disable_later_handlers() {
        let replies = turns(
            r#"
            bay.commands.on("fail", () => {throw Error("not available")});
            bay.commands.on("ok", () => 1);
        "#,
            &[
                json!({"kind":"command","id":"fail"}),
                json!({"kind":"command","id":"ok"}),
            ],
        );
        assert_eq!(replies[1]["error"], "not available");
        assert_eq!(replies[2]["result"], 1);
    }

    #[test]
    fn rejects_oversized_values_and_limits_calls_per_turn() {
        let input = vec![json!({"ok":true}); MAX_CALLS];
        let replies = turns(
            r#"
            for (let i = 0; i < 65; ++i) {
                try { await bay.settings.get(); } catch (e) { console.log(e.message); }
            }
        "#,
            &input,
        );
        assert_eq!(replies.len(), MAX_CALLS + 1);
        assert_eq!(replies[MAX_CALLS]["logs"][0], "plugin call limit exceeded");
        let replies = turns(
            "bay.commands.on('big', () => 'a'.repeat(300000))",
            &[json!({"kind":"command","id":"big"})],
        );
        assert_eq!(replies[1]["error"], "plugin result too large");
        assert!(read_frame(&mut Cursor::new(b"null\n"), 3).is_err());
        assert!(read_frame(&mut Cursor::new(b"null"), 4).is_err());
    }

    #[test]
    fn rejects_out_of_order_responses_and_duplicate_start() {
        for frame in [
            json!({"kind":"command","id":"out-of-order"}),
            json!({"ok":true,"error":"ambiguous"}),
            json!({"error":42}),
        ] {
            let mut input = Vec::new();
            let start = json!({"kind":"start","source":"await bay.settings.get()"});
            for msg in [start, frame] {
                write_frame(&mut input, &serde_json::to_vec(&msg).unwrap()).unwrap();
            }
            assert!(run(Cursor::new(input), io::sink(), false).is_err());
        }
        let start = "{\"kind\":\"start\",\"source\":\"\"}\n";
        assert!(run(Cursor::new(start.repeat(2)), io::sink(), false).is_err());
    }

    #[test]
    fn refuses_heap_overcommit_and_reports_unhandled_rejections() {
        for source in [
            "new ArrayBuffer(64 * 1024 * 1024)",
            "Promise.reject('failed job')",
        ] {
            let replies = turns(source, &[json!({"kind":"command","id":"ignored"})]);
            assert_eq!(replies.len(), 1);
            assert!(replies[0]["error"].is_string());
        }
    }

    #[test]
    fn slow_host_replies_do_not_time_out_javascript() {
        struct SlowReply(Cursor<&'static [u8]>);

        impl Read for SlowReply {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0.position() == 0 {
                    std::thread::sleep(TURN);
                }
                self.0.read(buf)
            }
        }

        let start =
            json!({"kind":"start","source":"console.log(await bay.storage.get({key:'count'}))"});

        let input =
            Cursor::new(format!("{start}\n")).chain(SlowReply(Cursor::new(b"{\"ok\":42}\n")));
        let sink = Sink::default();
        run(BufReader::new(input), sink.clone(), false).unwrap();
        let output = sink.0.borrow();
        let reply: Value =
            serde_json::from_slice(output.split(|byte| *byte == b'\n').nth(1).unwrap()).unwrap();
        assert_eq!(reply["error"], Value::Null);
        assert_eq!(reply["logs"], json!(["42"]));

        let input =
            Cursor::new(format!("{start}\n")).chain(SlowReply(Cursor::new(b"{\"ok\":42}\n")));
        let sink = Sink::default();
        run(BufReader::new(input), sink.clone(), true).unwrap();
        let output = sink.0.borrow();
        let report: crate::scratch::Report =
            serde_json::from_slice(output.split(|byte| *byte == b'\n').nth(1).unwrap()).unwrap();
        assert_eq!(report.error, None);
        assert_eq!(report.logs, ["42"]);
    }

    #[test]
    fn deadlines_and_unresolved_promises_end_the_generation() {
        for (body, expected) in [
            ("while(true){}", "execution deadline exceeded"),
            ("await new Promise(()=>{})", "unresolved plugin promise"),
        ] {
            let turn = json!({"kind":"command","id":"hang"});
            let replies = turns(
                &format!("bay.commands.on('hang',async () => {{ {body} }})"),
                &[turn.clone(), turn],
            );
            assert_eq!(replies.len(), 2);
            assert_eq!(replies[1]["error"], expected);
        }
    }

    #[test]
    fn a_detached_promise_cannot_resume_with_another_turns_gesture() {
        let replies = turns(
            r#"
          let release;
          bay.commands.on("arm", () => {
            new Promise(resolve => {release=resolve}).then(() => bay.browser.mutate({action:"close"}));
          });
          bay.commands.on("other", () => release());
        "#,
            &[
                json!({"kind":"command","id":"arm"}),
                json!({"kind":"command","id":"other"}),
            ],
        );
        assert_eq!(replies.len(), 2);
        assert!(replies[1]["error"].as_str().unwrap().contains("unfinished"));
        assert!(replies.iter().all(|reply| reply.get("call").is_none()));
    }
}
