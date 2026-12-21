//! `bay scripts test`: build a script, run it once in a background tab of its own, and report what it did.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::cdp::{Cdp, CdpFailure};
use crate::endpoint::{Endpoint, NOT_REACHABLE};
use crate::redact::redact;
use crate::scripts_store::random_hex;
use crate::urlmatch;
use crate::userscript::{Build, SOURCE_URL_PREFIX, SourceMap, rules};
use crate::util::clip;

pub const CONNECT_TIMEOUT: u64 = 10_000;
pub const RUN_TIMEOUT: u64 = 30_000;
pub const LOAD_GRACE: u64 = 10_000;
pub const CLEANUP_TIMEOUT: u64 = 5_000;
pub const EXPECT_POLL: u64 = 100;
pub const MAX_PAGE_ERRORS: usize = 5;
pub const MAX_TEXT: usize = 2_000;

const PRELUDE: &str = r#"(() => {
const mark = __MARK__, rules = __RULES__, debug = console.debug.bind(console), href = location.href, top = window.top === window;
const verdict = (__MATCHER__)(rules, href);
if (rules.noframes && !top) { debug(mark, "skip", href, top, "@noframes"); return; }
if (verdict !== "run") { debug(mark, "skip", href, top, verdict); return; }
const run = () => {
debug(mark, "start", href, top, "");
try {
"#;

const POSTLUDE: &str = r#"} finally {
debug(mark, "done", href, top, "");
}
};
const afterDomReady = (next) => document.readyState === "loading" ? document.addEventListener("DOMContentLoaded", next, { once: true }) : next();
const idle = () => { let ran = false; const go = () => { if (!ran) { ran = true; run(); } }; if (document.readyState === "complete") go(); else { window.addEventListener("load", go, { once: true }); setTimeout(go, 200); } };
if (rules.runAt === "document-start") run();
else if (rules.runAt === "document-end") afterDomReady(run);
else afterDomReady(idle);
})();
//# sourceURL=__SOURCE_URL__
"#;

const EXPECT_WRAPPER: &str = r#"(async () => {
const value = await (
__EXPRESSION__
);
let shown;
if (value === undefined) shown = { undefined: true };
else if (value === null || ["string", "number", "boolean"].includes(typeof value)) shown = { value };
else if (typeof value === "bigint" || typeof value === "symbol" || typeof value === "function") shown = { value: String(value) };
else {
try { shown = { value: JSON.parse(JSON.stringify(value)) }; } catch { shown = { value: Object.prototype.toString.call(value) }; }
if (typeof Node !== "undefined" && value instanceof Node) shown = { value: value.nodeName ? `<${value.nodeName.toLowerCase()}>` : String(value) };
}
return { truthy: Boolean(value), ...shown };
})()"#;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExpectResult {
    pub truthy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(rename = "undefined", skip_serializing_if = "std::ops::Not::not")]
    pub was_undefined: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FrameResult {
    pub url: String,
    pub top: bool,
    pub state: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    pub at: String,
    pub frame: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExceptionEntry {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub frame: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub script: String,
    pub url: String,
    pub final_url: Option<String>,
    pub run_at: String,
    pub frames: Vec<FrameResult>,
    pub console: Vec<ConsoleEntry>,
    pub exceptions: Vec<ExceptionEntry>,
    pub page_errors: Vec<ExceptionEntry>,
    pub page_console: u64,
    pub expect: Option<ExpectResult>,
    pub screenshot: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub kept: Option<String>,
}

impl Report {
    pub fn new(script: String, url: String, run_at: String) -> Self {
        Self {
            script,
            url,
            final_url: None,
            run_at,
            frames: Vec::new(),
            console: Vec::new(),
            exceptions: Vec::new(),
            page_errors: Vec::new(),
            page_console: 0,
            expect: None,
            screenshot: None,
            warnings: Vec::new(),
            error: None,
            kept: None,
        }
    }

    pub fn ran(&self) -> bool {
        self.frames
            .iter()
            .any(|f| f.state == "start" || f.state == "done")
    }

    pub fn unsettled(&self) -> i64 {
        let count = |s: &str| self.frames.iter().filter(|f| f.state == s).count() as i64;
        (count("start") - count("done")).max(0)
    }

    pub fn ok(&self) -> bool {
        self.error.is_none()
            && self.ran()
            && self.exceptions.is_empty()
            && self.unsettled() == 0
            && self
                .expect
                .as_ref()
                .is_none_or(|e| e.error.is_none() && e.truthy)
    }

    pub fn to_dict(&self) -> Value {
        json!({
            "ok": self.ok(),
            "ran": self.ran(),
            "unfinished_passes": self.unsettled(),
            "script": self.script,
            "url": self.url,
            "final_url": self.final_url,
            "run_at": self.run_at,
            "frames": self.frames,
            "console": self.console,
            "exceptions": self.exceptions,
            "page_errors": self.page_errors,
            "page_console_messages": self.page_console,
            "expect": self.expect,
            "screenshot": self.screenshot,
            "warnings": self.warnings,
            "error": self.error,
            "kept_target": self.kept,
        })
    }
}

#[derive(Debug, Clone)]
pub enum TestFailure {
    Message(String),
    Interrupted,
}

pub fn wrap(build: &Build, mark: &str) -> (String, String, usize) {
    let source_url = format!("{SOURCE_URL_PREFIX}{}.user.js", build.meta.id);
    let rules = rules(&build.meta).unwrap_or(Value::Null);
    let head = PRELUDE
        .replace("__MARK__", &serde_json::to_string(mark).unwrap_or_default())
        .replace("__RULES__", &rules.to_string())
        .replace("__MATCHER__", &urlmatch::matcher_js());
    let body = format!("{}\n", build.js.trim_end_matches('\n'));
    let tail = POSTLUDE.replace("__SOURCE_URL__", &source_url);
    let offset = head.matches('\n').count();
    (head + &body + &tail, source_url, offset)
}

struct RunState {
    report: Report,
    map: SourceMap,
    script_filename: String,
    source_url: String,
    mark: String,
    location_regex: Regex,
    body_start: i64,
    body_end: i64,
    target_id: Option<String>,
    top_session: Option<String>,
    top_settled: bool,
    loaded: bool,
    full_source: String,
}

impl RunState {
    fn mapped(&self, line: i64, column: i64) -> String {
        if line < self.body_start || line >= self.body_end {
            return "bay test wrapper".into();
        }
        if let Some((source, line, column)) = self.map.lookup(line, column) {
            return format!("{source}:{line}:{column}");
        }
        format!(
            "{} (compiled):{}:{}",
            self.script_filename,
            line - self.body_start + 1,
            column + 1
        )
    }

    fn map_text(&self, text: &str) -> String {
        self.location_regex
            .replace_all(text, |caps: &regex::Captures<'_>| {
                let n = |i| {
                    caps.get(i)
                        .and_then(|v| v.as_str().parse::<i64>().ok())
                        .unwrap_or(1)
                };
                self.mapped(n(1) - 1, n(2) - 1)
            })
            .into_owned()
    }

    fn our_frame<'a>(&self, container: &'a Value) -> Option<&'a Value> {
        container
            .get("stackTrace")
            .and_then(|s| s.get("callFrames"))
            .and_then(Value::as_array)?
            .iter()
            .find(|f| f.get("url").and_then(Value::as_str) == Some(self.source_url.as_str()))
    }

    fn iframe_tag(&self, session: Option<&str>) -> Option<String> {
        (session != self.top_session.as_deref()).then(|| "iframe".into())
    }

    fn on_console(&mut self, params: &Value, session: Option<&str>) {
        let args: Vec<&Value> = params
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter(|v| v.is_object()).collect())
            .unwrap_or_default();
        if args.first().and_then(|a| a["value"].as_str()) == Some(self.mark.as_str()) {
            let val = |i: usize| args.get(i + 1).and_then(|a| a.get("value"));
            let state = val(0).map(js_text).unwrap_or_default();
            let top = val(2).is_some_and(js_bool);
            self.report.frames.push(FrameResult {
                url: val(1).map(js_text).unwrap_or_default(),
                top,
                state: state.clone(),
                detail: val(3).map(js_text),
            });
            if top && matches!(state.as_str(), "done" | "skip") {
                self.top_settled = true;
            }
            return;
        }
        let Some(frame) = self.our_frame(params) else {
            self.report.page_console += 1;
            return;
        };
        let text = args
            .iter()
            .map(|a| describe_arg(a))
            .collect::<Vec<_>>()
            .join(" ");
        let kind = params.get("type").and_then(Value::as_str).unwrap_or("log");
        let line = frame["lineNumber"].as_i64().unwrap_or(0);
        let col = frame["columnNumber"].as_i64().unwrap_or(0);
        self.report.console.push(ConsoleEntry {
            level: level(kind),
            text: clip_text(&self.map_text(&text)),
            at: self.mapped(line, col),
            frame: self.iframe_tag(session),
        });
    }

    fn on_exception(&mut self, details: &Value, session: Option<&str>) {
        let exc = details.get("exception").filter(|v| v.is_object());
        let desc = exc
            .and_then(|e| e.get("description").or_else(|| e.get("value")))
            .map(js_text);
        let text = details
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("Uncaught");
        let message = match desc {
            Some(d) if matches!(text, "Uncaught" | "Uncaught (in promise)") => {
                format!("{text} {d}")
            }
            Some(d) => d,
            None => text.into(),
        };
        let frame = self.our_frame(details);
        let url = details
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ours = frame.is_some() || url == self.source_url || message.contains(&self.source_url);
        let loc_src = frame.or((url == self.source_url).then_some(details));
        let entry = ExceptionEntry {
            text: clip_text(&self.map_text(&message)),
            at: loc_src.map(|s| {
                self.mapped(
                    s["lineNumber"].as_i64().unwrap_or(0),
                    s["columnNumber"].as_i64().unwrap_or(0),
                )
            }),
            frame: self.iframe_tag(session),
        };
        if ours {
            self.report.exceptions.push(entry);
        } else if self.report.page_errors.len() < MAX_PAGE_ERRORS {
            self.report.page_errors.push(entry);
        }
    }
}

fn level(kind: &str) -> String {
    match kind {
        "warning" => "warn",
        "startGroup" => "group",
        "startGroupCollapsed" => "groupCollapsed",
        "endGroup" => "groupEnd",
        other => other,
    }
    .into()
}

pub fn describe_arg(arg: &Value) -> String {
    if let Some(preview) = arg.get("preview").filter(|v| v.is_object()) {
        return preview_text(preview);
    }
    if let Some(value) = arg.get("value") {
        return match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
    }
    if let Some(value) = arg.get("unserializableValue") {
        return js_text(value);
    }
    if arg["type"].as_str() == Some("undefined") {
        return "undefined".into();
    }
    arg["description"]
        .as_str()
        .or_else(|| arg["className"].as_str())
        .or_else(|| arg["type"].as_str())
        .unwrap_or("?")
        .into()
}

fn preview_text(data: &Value) -> String {
    let is_array = data["subtype"].as_str() == Some("array");
    let mut items: Vec<String> = data["properties"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.is_object())
        .map(|prop| {
            let mut val = prop
                .get("value")
                .map(js_text)
                .unwrap_or_else(|| prop["type"].as_str().unwrap_or("?").into());
            if prop["type"].as_str() == Some("string") {
                val = Value::String(val).to_string();
            }
            if is_array {
                val
            } else {
                format!("{}: {val}", prop["name"].as_str().unwrap_or(""))
            }
        })
        .collect();
    if data["overflow"].as_bool() == Some(true) {
        items.push("…".into());
    }
    if is_array {
        return format!("[{}]", items.join(", "));
    }
    let desc = data["description"].as_str();
    let simple = data["type"].as_str() == Some("object")
        && data["subtype"].as_str().is_none_or(str::is_empty)
        && matches!(desc, Some("Object") | None);
    if simple {
        return format!("{{{}}}", items.join(", "));
    }
    let head = desc.or_else(|| data["type"].as_str()).unwrap_or("?");
    if items.is_empty() {
        head.into()
    } else {
        format!("{head} {{{}}}", items.join(", "))
    }
}

pub fn clip_text(text: &str) -> String {
    clip(text, MAX_TEXT)
}

pub fn js_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn js_bool(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Null => false,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub fn json_stringify(value: &Value) -> String {
    value.to_string()
}

async fn evaluate_expect(
    cdp: &Cdp,
    session: &str,
    expression: &str,
) -> Result<ExpectResult, CdpFailure> {
    let reply = cdp
        .call(
            "Runtime.evaluate",
            &json!({
                "expression": EXPECT_WRAPPER.replace("__EXPRESSION__", expression),
                "returnByValue": true,
                "awaitPromise": true,
                "userGesture": false,
            }),
            Some(session),
            15_000,
        )
        .await?;
    if let Some(details) = reply.get("exceptionDetails").filter(|v| v.is_object()) {
        let msg = details
            .get("exception")
            .and_then(|e| e["description"].as_str())
            .or_else(|| details["text"].as_str())
            .unwrap_or("threw");
        return Ok(ExpectResult {
            error: Some(clip_text(msg)),
            ..Default::default()
        });
    }
    let Some(val) = reply
        .get("result")
        .and_then(|r| r.get("value"))
        .filter(|v| v.is_object())
    else {
        return Ok(ExpectResult {
            error: Some("the expression's value couldn't be read".into()),
            ..Default::default()
        });
    };
    Ok(ExpectResult {
        truthy: val.get("truthy").is_some_and(js_bool),
        value: val.get("value").cloned(),
        was_undefined: val.get("undefined").is_some_and(js_bool),
        error: None,
        expression: None,
    })
}

pub async fn evaluate_plain(
    cdp: &Cdp,
    session: &str,
    expression: &str,
) -> Result<Value, CdpFailure> {
    let reply = cdp
        .call(
            "Runtime.evaluate",
            &json!({"expression": expression, "returnByValue": true}),
            Some(session),
            15_000,
        )
        .await?;
    Ok(reply["result"].get("value").cloned().unwrap_or(Value::Null))
}

async fn listen_expect(
    cdp: &Cdp,
    session: &str,
    expression: Option<&str>,
    wait: f64,
) -> Result<Option<ExpectResult>, CdpFailure> {
    let wait = wait.max(0.0);
    let deadline = Instant::now() + Duration::from_secs_f64(wait);
    let Some(expr) = expression else {
        if wait > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
        }
        return Ok(None);
    };
    let mut outcome;
    loop {
        outcome = evaluate_expect(cdp, session, expr).await?;
        outcome.expression = Some(expr.into());
        if (outcome.error.is_none() && outcome.truthy) || Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(EXPECT_POLL)).await;
        if cdp.is_closed() {
            return Err(CdpFailure::Lost);
        }
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if !remaining.is_zero() {
        tokio::time::sleep(remaining).await;
    }
    Ok(Some(outcome))
}

async fn capture_screenshot(cdp: &Cdp, session: &str, path: &str) -> Result<String, String> {
    let shot = cdp
        .call(
            "Page.captureScreenshot",
            &json!({"format": "png"}),
            Some(session),
            10_000,
        )
        .await
        .map_err(|e| format!("no screenshot: {}", e.message()))?;
    let data = shot["data"]
        .as_str()
        .ok_or("no screenshot: Page.captureScreenshot returned no image")?;
    let target = std::path::absolute(Path::new(path)).unwrap_or_else(|_| PathBuf::from(path));
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "no screenshot: the image wasn't base64")?;
    std::fs::write(&target, bytes).map_err(|e| format!("no screenshot: {e}"))?;
    Ok(target.to_string_lossy().into_owned())
}

fn handle_event(
    state: &Arc<Mutex<RunState>>,
    cdp: &Cdp,
    method: &str,
    params: &Value,
    session: Option<&str>,
) {
    match method {
        "Runtime.consoleAPICalled" => state.lock().expect("state").on_console(params, session),
        "Runtime.exceptionThrown" => {
            let details = params
                .get("exceptionDetails")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            state.lock().expect("state").on_exception(&details, session);
        }
        "Page.loadEventFired" => {
            let mut s = state.lock().expect("state");
            if session == s.top_session.as_deref() {
                s.loaded = true;
            }
        }
        "Target.attachedToTarget" => {
            let Some(child) = params["sessionId"].as_str() else {
                return;
            };
            let (top, target, source) = {
                let s = state.lock().expect("state");
                (
                    s.top_session.clone(),
                    s.target_id.clone(),
                    s.full_source.clone(),
                )
            };
            let attached_target = params["targetInfo"]["targetId"].as_str();
            if top.as_deref() == Some(child)
                || (target.is_some() && attached_target == target.as_deref())
            {
                return;
            }
            let waiting = params["waitingForDebugger"].as_bool().unwrap_or(false);
            let (cdp, child) = (cdp.clone(), child.to_owned());
            tokio::spawn(async move {
                for (m, p) in [
                    ("Runtime.enable", json!({})),
                    ("Page.enable", json!({})),
                    (
                        "Page.addScriptToEvaluateOnNewDocument",
                        json!({"source": source}),
                    ),
                    (
                        "Target.setAutoAttach",
                        json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
                    ),
                ] {
                    let _ = cdp.call(m, &p, Some(&child), 15_000).await;
                }
                if waiting {
                    let _ = cdp
                        .call(
                            "Runtime.runIfWaitingForDebugger",
                            &json!({}),
                            Some(&child),
                            15_000,
                        )
                        .await;
                }
            });
        }
        _ => {}
    }
}

pub struct TestOptions {
    pub expect: Option<String>,
    pub wait: f64,
    pub screenshot: Option<String>,
    pub keep: bool,
}

pub async fn run_test(
    build: &Build,
    url: &str,
    endpoint: &Endpoint,
    options: TestOptions,
) -> Result<Report, TestFailure> {
    let mut report = Report::new(
        build.path.to_string_lossy().into_owned(),
        url.into(),
        build.meta.run_at.clone(),
    );
    report
        .warnings
        .extend(build.meta.warnings.iter().chain(&build.warnings).cloned());
    if build.meta.world == "ISOLATED" {
        report.warnings.push(
            "@inject-into content: this test runs the script in the page's world (bay command connections can't \
             create isolated worlds); installed, it runs in an isolated world and can't see page globals"
                .into(),
        );
    }

    let mark = random_hex(12);
    let initial_url = format!("about:blank#bay-script-test-{mark}");
    let (source, source_url, offset) = wrap(build, &mark);
    let body_lines = build.js.matches('\n').count() as i64 + i64::from(!build.js.ends_with('\n'));
    let script_filename = build
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "script".into());
    let location_regex = Regex::new(&format!("{}:(\\d+):(\\d+)", regex::escape(&source_url)))
        .expect("location regex");
    let state = Arc::new(Mutex::new(RunState {
        report,
        map: SourceMap::new(build.sourcemap.as_ref(), offset as i64),
        script_filename,
        source_url,
        mark,
        location_regex,
        body_start: offset as i64,
        body_end: offset as i64 + body_lines,
        target_id: None,
        top_session: None,
        top_settled: false,
        loaded: false,
        full_source: source.clone(),
    }));

    let cdp = Cdp::new();
    let interrupt = crate::signals::interrupted();
    tokio::pin!(interrupt);
    let opened = tokio::select! {
        result = cdp.open(&endpoint.ws, CONNECT_TIMEOUT) => result,
        result = &mut interrupt => {
            cdp.close().await;
            return Err(match result {
                Ok(()) => TestFailure::Interrupted,
                Err(e) => TestFailure::Message(format!("couldn't listen for termination signals: {e}")),
            });
        }
    };
    if let Err(error) = opened {
        cdp.close().await;
        return Err(TestFailure::Message(if endpoint.explicit {
            redact(&format!("can't connect to {} ({error})", endpoint.source))
        } else {
            NOT_REACHABLE.into()
        }));
    }

    let pump = tokio::spawn({
        let (cdp, state) = (cdp.clone(), state.clone());
        async move {
            loop {
                let event = cdp.next_event().await;
                if event["closed"].as_bool() == Some(true) {
                    break;
                }
                if let Some(method) = event["method"].as_str() {
                    let params = event.get("params").cloned().unwrap_or_else(|| json!({}));
                    handle_event(&state, &cdp, method, &params, event["sessionId"].as_str());
                }
            }
        }
    });

    let (mut target, mut session, mut script_id) = (None, None, None);
    let (cancelled, acquiring) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut steps = Box::pin(async {
        acquiring.store(true, Ordering::SeqCst);
        let created = cdp
            .call(
                "Target.createTarget",
                &json!({"url": initial_url, "background": true}),
                None,
                15_000,
            )
            .await?;
        let target_id = created["targetId"]
            .as_str()
            .ok_or_else(|| CdpFailure::Cdp("Target.createTarget returned no targetId".into()))?
            .to_owned();
        target = Some(target_id.clone());
        acquiring.store(false, Ordering::SeqCst);
        state.lock().expect("state").target_id = Some(target_id.clone());
        if cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }

        acquiring.store(true, Ordering::SeqCst);
        let attached = cdp
            .call(
                "Target.attachToTarget",
                &json!({"targetId": target_id, "flatten": true}),
                None,
                15_000,
            )
            .await?;
        let session_id = attached["sessionId"]
            .as_str()
            .ok_or_else(|| CdpFailure::Cdp("Target.attachToTarget returned no sessionId".into()))?
            .to_owned();
        session = Some(session_id.clone());
        acquiring.store(false, Ordering::SeqCst);
        if cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }

        cdp.call("Runtime.enable", &json!({}), Some(&session_id), 15_000)
            .await?;
        cdp.call("Page.enable", &json!({}), Some(&session_id), 15_000)
            .await?;
        state.lock().expect("state").top_session = Some(session_id.clone());

        acquiring.store(true, Ordering::SeqCst);
        let added = cdp
            .call(
                "Page.addScriptToEvaluateOnNewDocument",
                &json!({"source": source}),
                Some(&session_id),
                15_000,
            )
            .await?;
        script_id = added["identifier"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        acquiring.store(false, Ordering::SeqCst);
        if cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }

        if !build.meta.noframes {
            cdp.call(
                "Target.setAutoAttach",
                &json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
                Some(&session_id),
                15_000,
            )
            .await?;
        }

        let nav = cdp
            .call(
                "Page.navigate",
                &json!({"url": url}),
                Some(&session_id),
                RUN_TIMEOUT,
            )
            .await?;
        if let Some(err) = nav["errorText"].as_str().filter(|s| !s.is_empty()) {
            state.lock().expect("state").report.error = Some(format!("couldn't open {url}: {err}"));
            return Ok::<(), CdpFailure>(());
        }

        if !wait_state(&cdp, &state, |s| s.top_settled, RUN_TIMEOUT).await? {
            let mut s = state.lock().expect("state");
            s.report.error = Some(if s.report.unsettled() > 0 {
                format!(
                    "the script's first pass in the top frame didn't finish within {}s (an endless loop?)",
                    RUN_TIMEOUT / 1000
                )
            } else {
                format!(
                    "the top frame didn't run or skip the script within {}s",
                    RUN_TIMEOUT / 1000
                )
            });
            return Ok(());
        }

        wait_state(&cdp, &state, |s| s.loaded, LOAD_GRACE).await?;
        if let Ok(info) = cdp
            .call(
                "Target.getTargetInfo",
                &json!({"targetId": target_id}),
                None,
                15_000,
            )
            .await
        {
            state.lock().expect("state").report.final_url = info["targetInfo"]["url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
        }

        let expect =
            listen_expect(&cdp, &session_id, options.expect.as_deref(), options.wait).await?;
        state.lock().expect("state").report.expect = expect;

        if !build.meta.noframes {
            let frames = evaluate_plain(
                &cdp,
                &session_id,
                "document.querySelectorAll(\"iframe, frame\").length",
            )
            .await
            .unwrap_or(Value::Null)
            .as_i64()
            .unwrap_or(0);
            let mut s = state.lock().expect("state");
            let reported = s
                .report
                .frames
                .iter()
                .filter(|f| !f.top && matches!(f.state.as_str(), "done" | "skip"))
                .count() as i64;
            if frames > reported {
                s.report.warnings.push(format!(
                    "{} of the page's {frames} iframes never reported back: they hadn't loaded, or they show \
                     an extension's or the browser's own page, which Bay's control connection never reaches (a \
                     --port test server does)",
                    frames - reported
                ));
            }
        }

        if let Some(path) = &options.screenshot {
            let captured = capture_screenshot(&cdp, &session_id, path).await;
            let mut s = state.lock().expect("state");
            match captured {
                Ok(p) => s.report.screenshot = Some(p),
                Err(w) => s.report.warnings.push(w),
            }
        }
        Ok::<(), CdpFailure>(())
    });

    let (steps_res, interrupted) = tokio::select! {
        res = &mut steps => (res, None),
        res = &mut interrupt => {
            cancelled.store(true, Ordering::SeqCst);
            if acquiring.load(Ordering::SeqCst) {
                let _ = tokio::time::timeout(Duration::from_millis(CLEANUP_TIMEOUT), &mut steps).await;
            }
            (Ok(()), Some(res))
        }
    };
    drop(steps);

    if let Some(interrupted) = interrupted {
        pump.abort();
        let _ = pump.await;
        if target.is_none()
            && !options.keep
            && let Ok(targets) = cdp
                .call("Target.getTargets", &json!({}), None, CLEANUP_TIMEOUT)
                .await
        {
            target = targets["targetInfos"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|info| info["url"] == initial_url && info["type"] == "page")
                .and_then(|info| info["targetId"].as_str())
                .map(str::to_owned);
        }
        cleanup(
            &cdp,
            target.as_deref(),
            script_id.as_deref(),
            session.as_deref(),
            options.keep,
        )
        .await;
        cdp.close().await;
        return Err(match interrupted {
            Ok(()) => TestFailure::Interrupted,
            Err(e) => TestFailure::Message(format!("couldn't listen for termination signals: {e}")),
        });
    }

    match steps_res {
        Ok(()) => {}
        Err(CdpFailure::Lost) => {
            cleanup(
                &cdp,
                target.as_deref(),
                script_id.as_deref(),
                session.as_deref(),
                false,
            )
            .await;
            pump.abort();
            cdp.close().await;
            return Err(TestFailure::Message(if endpoint.explicit {
                redact(&format!("lost the connection to {}", endpoint.source))
            } else {
                NOT_REACHABLE.into()
            }));
        }
        Err(CdpFailure::Cdp(msg)) => state.lock().expect("state").report.error = Some(redact(&msg)),
    }

    cleanup(
        &cdp,
        target.as_deref(),
        script_id.as_deref(),
        session.as_deref(),
        options.keep,
    )
    .await;
    pump.abort();
    cdp.close().await;

    let mut report = state.lock().expect("state").report.clone();
    if options.keep {
        report.kept = target;
    }
    Ok(report)
}

async fn wait_state(
    cdp: &Cdp,
    state: &Arc<Mutex<RunState>>,
    ready: impl Fn(&RunState) -> bool,
    timeout_ms: u64,
) -> Result<bool, CdpFailure> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if ready(&state.lock().expect("state")) {
            return Ok(true);
        }
        if cdp.is_closed() {
            return Err(CdpFailure::Lost);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn cleanup(
    cdp: &Cdp,
    target: Option<&str>,
    script: Option<&str>,
    session: Option<&str>,
    keep: bool,
) {
    if keep {
        return;
    }
    if let (Some(script), Some(session)) = (script, session) {
        let _ = cdp
            .call(
                "Page.removeScriptToEvaluateOnNewDocument",
                &json!({"identifier": script}),
                Some(session),
                CLEANUP_TIMEOUT,
            )
            .await;
    }
    if let Some(target) = target {
        let _ = cdp
            .call(
                "Target.closeTarget",
                &json!({"targetId": target}),
                None,
                CLEANUP_TIMEOUT,
            )
            .await;
    }
}

pub fn format_report(report: &Report) -> String {
    let mut lines: Vec<String> = report
        .warnings
        .iter()
        .map(|w| format!("warning: {w}"))
        .collect();
    lines.push(format!(
        "url: {}",
        report.final_url.as_deref().unwrap_or(&report.url)
    ));

    let top = report.frames.iter().rfind(|f| f.top);
    if let Some(last) = top {
        lines.push(match last.state.as_str() {
            "skip" => format!(
                "top frame: skipped ({})",
                last.detail.as_deref().unwrap_or("")
            ),
            "start" => format!(
                "top frame: ran at {}, but its first pass never finished",
                report.run_at
            ),
            _ => format!("top frame: ran at {}", report.run_at),
        });
    } else if report.error.is_none() {
        lines.push("top frame: the script never ran".into());
    }

    let sub: Vec<_> = report.frames.iter().filter(|f| !f.top).collect();
    if !sub.is_empty() {
        let ran = sub.iter().filter(|f| f.state == "done").count();
        let skipped = sub.iter().filter(|f| f.state == "skip").count();
        lines.push(format!("iframes: ran in {ran}, skipped {skipped}"));
    }

    for entry in &report.console {
        let suffix = if entry.frame.is_some() {
            ", iframe"
        } else {
            ""
        };
        lines.push(format!(
            "console.{}: {}  ({}{suffix})",
            entry.level, entry.text, entry.at
        ));
    }
    for entry in &report.exceptions {
        let where_ = match &entry.at {
            Some(at) if !entry.text.contains(at) => format!("  ({at})"),
            _ => String::new(),
        };
        let frame = if entry.frame.is_some() {
            " in iframe"
        } else {
            ""
        };
        lines.push(format!("exception{frame}: {}{where_}", entry.text));
    }
    for entry in &report.page_errors {
        let first = entry.text.split('\n').next().unwrap_or("");
        lines.push(format!("page error (not from the script): {first}"));
    }
    if let Some(expect) = &report.expect {
        let expr = expect.expression.as_deref().unwrap_or("");
        if let Some(error) = &expect.error {
            lines.push(format!("expect: {expr} threw {error}"));
        } else {
            let val = if expect.was_undefined {
                "undefined".into()
            } else {
                expect.value.as_ref().unwrap_or(&Value::Null).to_string()
            };
            let verdict = if expect.truthy { "truthy" } else { "falsy" };
            lines.push(format!("expect: {expr} -> {} ({verdict})", clip_text(&val)));
        }
    }
    if let Some(shot) = &report.screenshot {
        lines.push(format!("screenshot: {shot}"));
    }
    if let Some(kept) = &report.kept {
        lines.push(format!("kept the tab open (target {kept})"));
    }
    lines.push(if report.ok() {
        "ok".into()
    } else {
        format!("failed: {}", failure(report))
    });
    redact(&lines.join("\n"))
}

pub fn failure(report: &Report) -> String {
    if let Some(error) = &report.error {
        return error.clone();
    }
    if !report.ran() {
        return "the script didn't run on this page".into();
    }
    if !report.exceptions.is_empty() {
        let n = report.exceptions.len();
        return format!("{n} uncaught exception{}", if n > 1 { "s" } else { "" });
    }
    if report.unsettled() > 0 {
        return "the script's first pass never finished in some frame (an endless loop?)".into();
    }
    "--expect wasn't truthy".into()
}
