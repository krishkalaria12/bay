//! `bay scripts test`: build a script, run it once in a background tab of its own, and report what it did.
//!
//! Mirrors apps/cli/src/scriptsTest.ts. The script is registered at document start, runs where its metadata says,
//! and its console output, exceptions and frames are collected from the DevTools connection. Positions map back to
//! the source through the build's source map.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};

use crate::cdp::{Cdp, CdpFailure};
use crate::endpoint::{Endpoint, NOT_REACHABLE};
use crate::redact::redact;
use crate::scripts_store::random_hex;
use crate::urlmatch;
use crate::userscript::{Build, SOURCE_URL_PREFIX, SourceMap, rules};

pub const CONNECT_TIMEOUT: u64 = 10_000;
pub const RUN_TIMEOUT: u64 = 30_000;
pub const LOAD_GRACE: u64 = 10_000;
pub const CLEANUP_TIMEOUT: u64 = 5_000;
pub const EXPECT_POLL: u64 = 100;
pub const MAX_PAGE_ERRORS: usize = 5;
pub const MAX_TEXT: usize = 2_000;

const PRELUDE: &str = r#"(() => {
const mark = __MARK__;
const rules = __RULES__;
const debug = console.debug.bind(console);
const href = location.href;
const top = window.top === window;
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
const idle = () => {
let ran = false;
const go = () => { if (!ran) { ran = true; run(); } };
if (document.readyState === "complete") go();
else { window.addEventListener("load", go, { once: true }); setTimeout(go, 200); }
};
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

#[derive(Debug, Clone, Default)]
pub struct ExpectResult {
    pub truthy: bool,
    pub value: Option<Value>,
    /// The expression's value was `undefined`.
    pub was_undefined: bool,
    pub error: Option<String>,
    pub expression: Option<String>,
}

impl ExpectResult {
    fn to_dict(&self) -> Value {
        let mut map = serde_json::Map::new();

        map.insert("truthy".to_owned(), json!(self.truthy));

        if let Some(value) = &self.value {
            map.insert("value".to_owned(), value.clone());
        }

        if self.was_undefined {
            map.insert("undefined".to_owned(), json!(true));
        }

        if let Some(error) = &self.error {
            map.insert("error".to_owned(), json!(error));
        }

        if let Some(expression) = &self.expression {
            map.insert("expression".to_owned(), json!(expression));
        }

        Value::Object(map)
    }
}

#[derive(Debug, Clone)]
pub struct FrameResult {
    pub url: String,
    pub top: bool,
    pub state: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
    pub at: String,
    pub frame: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ExceptionEntry {
    pub text: String,
    pub at: Option<String>,
    pub frame: Option<String>,
}

/// What a test found, as the report prints it.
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
            .any(|frame| frame.state == "start" || frame.state == "done")
    }

    pub fn unsettled(&self) -> i64 {
        let starts = self
            .frames
            .iter()
            .filter(|frame| frame.state == "start")
            .count() as i64;
        let dones = self
            .frames
            .iter()
            .filter(|frame| frame.state == "done")
            .count() as i64;

        (starts - dones).max(0)
    }

    pub fn ok(&self) -> bool {
        if self.error.is_some()
            || !self.ran()
            || !self.exceptions.is_empty()
            || self.unsettled() > 0
        {
            return false;
        }

        self.expect
            .as_ref()
            .is_none_or(|expect| expect.error.is_none() && expect.truthy)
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
            "frames": self.frames.iter().map(|frame| json!({
                "url": frame.url,
                "top": frame.top,
                "state": frame.state,
                "detail": frame.detail,
            })).collect::<Vec<_>>(),
            "console": self.console.iter().map(|entry| json!({
                "level": entry.level,
                "text": entry.text,
                "at": entry.at,
                "frame": entry.frame,
            })).collect::<Vec<_>>(),
            "exceptions": self.exceptions.iter().map(exception_dict).collect::<Vec<_>>(),
            "page_errors": self.page_errors.iter().map(exception_dict).collect::<Vec<_>>(),
            "page_console_messages": self.page_console,
            "expect": self.expect.as_ref().map(ExpectResult::to_dict),
            "screenshot": self.screenshot,
            "warnings": self.warnings,
            "error": self.error,
            "kept_target": self.kept,
        })
    }
}

fn exception_dict(entry: &ExceptionEntry) -> Value {
    let mut map = serde_json::Map::new();

    map.insert("text".to_owned(), json!(entry.text));

    if let Some(at) = &entry.at {
        map.insert("at".to_owned(), json!(at));
    }

    map.insert("frame".to_owned(), json!(entry.frame));

    Value::Object(map)
}

/// A test that can't run at all, or was interrupted after its resources were cleaned up.
#[derive(Debug, Clone)]
pub enum TestFailure {
    Message(String),
    Interrupted,
}

/// The script's source with the test's prelude and postlude around it, its source URL, and how many lines come first.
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
    fn unsettled(&self) -> i64 {
        self.report.unsettled()
    }

    fn mapped(&self, line: i64, column: i64) -> String {
        if line < self.body_start || line >= self.body_end {
            return "bay test wrapper".to_owned();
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
            .replace_all(text, |captures: &regex::Captures<'_>| {
                let line = captures
                    .get(1)
                    .and_then(|value| value.as_str().parse::<i64>().ok())
                    .unwrap_or(1);
                let column = captures
                    .get(2)
                    .and_then(|value| value.as_str().parse::<i64>().ok())
                    .unwrap_or(1);

                self.mapped(line - 1, column - 1)
            })
            .into_owned()
    }

    fn ours<'a>(&self, frames: &'a [Value]) -> Option<&'a Value> {
        frames.iter().find(|frame| {
            frame.get("url").and_then(Value::as_str) == Some(self.source_url.as_str())
        })
    }

    fn on_console(&mut self, params: &Value, session: Option<&str>) {
        let args: Vec<&Value> = params
            .get("args")
            .and_then(Value::as_array)
            .map(|args| args.iter().filter(|arg| arg.is_object()).collect())
            .unwrap_or_default();
        let first_is_mark = args
            .first()
            .and_then(|arg| arg.get("value"))
            .and_then(Value::as_str)
            == Some(self.mark.as_str());
        if first_is_mark {
            let values: Vec<Option<&Value>> = args
                .iter()
                .skip(1)
                .take(4)
                .map(|arg| arg.get("value"))
                .collect();
            let value = |index: usize| values.get(index).copied().flatten();
            let state = value(0).map(js_text).unwrap_or_default();
            let href = value(1).map(js_text).unwrap_or_default();
            let top = value(2).map(js_bool).unwrap_or(false);
            let detail = value(3).map(js_text);

            self.report.frames.push(FrameResult {
                url: href,
                top,
                state: state.clone(),
                detail,
            });

            if top && (state == "done" || state == "skip") {
                self.top_settled = true;
            }

            return;
        }

        let frames: Vec<Value> = params
            .get("stackTrace")
            .and_then(|stack| stack.get("callFrames"))
            .and_then(Value::as_array)
            .map(|frames| {
                frames
                    .iter()
                    .filter(|frame| frame.is_object())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let ours = self.ours(&frames).cloned();

        let Some(frame) = ours else {
            self.report.page_console += 1;

            return;
        };

        let text = args
            .iter()
            .map(|arg| describe_arg(arg))
            .collect::<Vec<_>>()
            .join(" ");
        let kind = params.get("type").and_then(Value::as_str).unwrap_or("log");
        let mapped_text = self.map_text(&text);
        let line = frame.get("lineNumber").and_then(Value::as_i64).unwrap_or(0);
        let column = frame
            .get("columnNumber")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        self.report.console.push(ConsoleEntry {
            level: level(kind),
            text: clip_text(&mapped_text),
            at: self.mapped(line, column),
            frame: if session == self.top_session.as_deref() {
                None
            } else {
                Some("iframe".to_owned())
            },
        });
    }

    fn on_exception(&mut self, details: &Value, session: Option<&str>) {
        let exception = details
            .get("exception")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let description = exception
            .get("description")
            .or_else(|| exception.get("value"));
        let text = details
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("Uncaught");
        let description = description.map(js_text);
        let message = match &description {
            Some(description) if text == "Uncaught" || text == "Uncaught (in promise)" => {
                format!("{text} {description}")
            }
            Some(description) => description.clone(),
            None => text.to_owned(),
        };
        let frames: Vec<Value> = details
            .get("stackTrace")
            .and_then(|stack| stack.get("callFrames"))
            .and_then(Value::as_array)
            .map(|frames| {
                frames
                    .iter()
                    .filter(|frame| frame.is_object())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let frame = self.ours(&frames).cloned();
        let url = details
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let ours = frame.is_some() || url == self.source_url || message.contains(&self.source_url);
        let mapped = self.map_text(&message);
        let mut entry = ExceptionEntry {
            text: clip_text(&mapped),
            at: None,
            frame: if session == self.top_session.as_deref() {
                None
            } else {
                Some("iframe".to_owned())
            },
        };

        if let Some(frame) = &frame {
            let line = frame.get("lineNumber").and_then(Value::as_i64).unwrap_or(0);
            let column = frame
                .get("columnNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0);

            entry.at = Some(self.mapped(line, column));
        } else if url == self.source_url {
            let line = details
                .get("lineNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let column = details
                .get("columnNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0);

            entry.at = Some(self.mapped(line, column));
        }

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
    .to_owned()
}

/// What a console argument prints as, the way the browser shows it.
pub fn describe_arg(arg: &Value) -> String {
    if let Some(preview) = arg.get("preview").filter(|value| value.is_object()) {
        return preview_text(preview);
    }

    if let Some(value) = arg.get("value") {
        return match value {
            Value::String(text) => text.clone(),
            other => json_stringify(other),
        };
    }

    if let Some(value) = arg.get("unserializableValue") {
        return js_text(value);
    }

    if arg.get("type").and_then(Value::as_str) == Some("undefined") {
        return "undefined".to_owned();
    }

    let fallback = arg
        .get("description")
        .and_then(Value::as_str)
        .or_else(|| arg.get("className").and_then(Value::as_str))
        .or_else(|| arg.get("type").and_then(Value::as_str))
        .unwrap_or("?");

    fallback.to_owned()
}

fn preview_text(data: &Value) -> String {
    let mut items: Vec<String> = Vec::new();
    let properties: Vec<&Value> = data
        .get("properties")
        .and_then(Value::as_array)
        .map(|properties| properties.iter().filter(|prop| prop.is_object()).collect())
        .unwrap_or_default();

    for prop in properties {
        let mut value = match prop.get("value") {
            Some(value) => js_text(value),
            None => prop
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_owned(),
        };

        if prop.get("type").and_then(Value::as_str) == Some("string") {
            value = json_stringify(&Value::String(value));
        }

        items.push(
            if data.get("subtype").and_then(Value::as_str) == Some("array") {
                value
            } else {
                format!(
                    "{}: {value}",
                    prop.get("name").and_then(Value::as_str).unwrap_or("")
                )
            },
        );
    }

    if data.get("overflow").and_then(Value::as_bool) == Some(true) {
        items.push("…".to_owned());
    }

    if data.get("subtype").and_then(Value::as_str) == Some("array") {
        return format!("[{}]", items.join(", "));
    }

    let description = data.get("description").and_then(Value::as_str);
    let simple = data.get("type").and_then(Value::as_str) == Some("object")
        && data
            .get("subtype")
            .and_then(Value::as_str)
            .is_none_or(|subtype| subtype.is_empty())
        && (description == Some("Object") || description.is_none());

    if simple {
        return format!("{{{}}}", items.join(", "));
    }

    let head = description
        .or_else(|| data.get("type").and_then(Value::as_str))
        .unwrap_or("?");

    if items.is_empty() {
        head.to_owned()
    } else {
        format!("{} {{{}}}", head, items.join(", "))
    }
}

pub fn clip_text(text: &str) -> String {
    let length = text.chars().count();

    if length <= MAX_TEXT {
        return text.to_owned();
    }

    let kept: String = text.chars().take(MAX_TEXT).collect();

    format!("{kept}… ({} more characters)", length - MAX_TEXT)
}

/// `String(value)` for a JSON value.
pub fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(true) => "true".to_owned(),
        Value::Bool(false) => "false".to_owned(),
        other => other.to_string(),
    }
}

fn js_bool(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Null => false,
        Value::Number(number) => number.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `JSON.stringify`, which returns undefined for values JSON can't hold; CDP only sends holdable ones.
pub fn json_stringify(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        other => other.to_string(),
    }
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

    if let Some(details) = reply
        .get("exceptionDetails")
        .filter(|value| value.is_object())
    {
        let exception = details.get("exception").filter(|value| value.is_object());

        return Ok(ExpectResult {
            truthy: false,
            error: Some(clip_text(
                exception
                    .and_then(|exception| exception.get("description"))
                    .and_then(Value::as_str)
                    .or_else(|| details.get("text").and_then(Value::as_str))
                    .unwrap_or("threw"),
            )),
            ..ExpectResult::default()
        });
    }

    let Some(value) = reply.get("result").and_then(|result| result.get("value")) else {
        return Ok(ExpectResult {
            truthy: false,
            error: Some("the expression's value couldn't be read".to_owned()),
            ..ExpectResult::default()
        });
    };

    if !value.is_object() {
        return Ok(ExpectResult {
            truthy: false,
            error: Some("the expression's value couldn't be read".to_owned()),
            ..ExpectResult::default()
        });
    }

    Ok(ExpectResult {
        truthy: value.get("truthy").map(js_bool).unwrap_or(false),
        value: value.get("value").cloned(),
        was_undefined: value.get("undefined").map(js_bool).unwrap_or(false),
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

    Ok(reply
        .get("result")
        .and_then(|result| result.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

/// Listens for `wait` seconds after the run: asks the expression again every poll until truthy, then listens the
/// rest of the wait either way (Chrome reports an unhandled rejection about a second late).
async fn listen_expect(
    cdp: &Cdp,
    session: &str,
    expression: Option<&str>,
    wait: f64,
) -> Result<Option<ExpectResult>, CdpFailure> {
    let wait = Duration::try_from_secs_f64(wait)
        .map_err(|_| CdpFailure::Cdp("Invalid wait duration.".into()))?;
    let deadline = Instant::now()
        .checked_add(wait)
        .ok_or_else(|| CdpFailure::Cdp("Wait duration is too long.".into()))?;

    let Some(expression) = expression else {
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }

        return Ok(None);
    };

    let mut outcome;

    loop {
        outcome = evaluate_expect(cdp, session, expression).await?;
        outcome.expression = Some(expression.to_owned());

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
        outcome.expression = Some(expression.to_owned());
    }

    Ok(Some(outcome))
}

async fn capture_screenshot(cdp: &Cdp, session: &str, path: &str) -> Result<String, String> {
    use base64::Engine;

    let shot = cdp
        .call(
            "Page.captureScreenshot",
            &json!({"format": "png"}),
            Some(session),
            10_000,
        )
        .await;

    let shot = match shot {
        Ok(shot) => shot,
        Err(error) => return Err(format!("no screenshot: {}", error.message())),
    };
    let data = shot.get("data").and_then(Value::as_str);

    let Some(data) = data else {
        return Err("no screenshot: Page.captureScreenshot returned no image".to_owned());
    };
    let target = std::path::absolute(Path::new(path)).unwrap_or_else(|_| PathBuf::from(path));

    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let decoded = base64::engine::general_purpose::STANDARD.decode(data);

    let Ok(bytes) = decoded else {
        return Err("no screenshot: the image wasn't base64".to_owned());
    };

    std::fs::write(&target, bytes).map_err(|error| format!("no screenshot: {error}"))?;

    Ok(target.to_string_lossy().into_owned())
}

fn target_field<'a>(params: &'a Value, field: &str) -> Option<&'a str> {
    params.get(field).and_then(Value::as_str)
}

fn handle_event(
    state: &Arc<Mutex<RunState>>,
    cdp: &Cdp,
    method: &str,
    params: &Value,
    session: Option<&str>,
) {
    match method {
        "Runtime.consoleAPICalled" => {
            state
                .lock()
                .expect("the run's state is never poisoned")
                .on_console(params, session);
        }
        "Runtime.exceptionThrown" => {
            let details = params
                .get("exceptionDetails")
                .filter(|value| value.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));

            state
                .lock()
                .expect("the run's state is never poisoned")
                .on_exception(&details, session);
        }
        "Page.loadEventFired" => {
            let mut state = state.lock().expect("the run's state is never poisoned");

            if session == state.top_session.as_deref() {
                state.loaded = true;
            }
        }
        "Target.attachedToTarget" => {
            let Some(child) = target_field(params, "sessionId") else {
                return;
            };
            let (top, target) = {
                let state = state.lock().expect("the run's state is never poisoned");

                (state.top_session.clone(), state.target_id.clone())
            };
            let attached_target = params
                .get("targetInfo")
                .and_then(|info| info.get("targetId"))
                .and_then(Value::as_str);

            // The test's own tab is attached by hand; an auto-attach of the same tab would register the script twice.
            if top.as_deref() == Some(child)
                || (target.is_some() && attached_target == target.as_deref())
            {
                return;
            }

            let waiting = params
                .get("waitingForDebugger")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cdp = cdp.clone();
            let child = child.to_owned();
            let source = state
                .lock()
                .expect("the run's state is never poisoned")
                .full_source
                .clone();

            tokio::spawn(async move {
                let _ = cdp
                    .call("Runtime.enable", &json!({}), Some(&child), 15_000)
                    .await;
                let _ = cdp
                    .call("Page.enable", &json!({}), Some(&child), 15_000)
                    .await;
                let _ = cdp
                    .call(
                        "Page.addScriptToEvaluateOnNewDocument",
                        &json!({"source": source}),
                        Some(&child),
                        15_000,
                    )
                    .await;
                let _ = cdp
                    .call(
                        "Target.setAutoAttach",
                        &json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
                        Some(&child),
                        15_000,
                    )
                    .await;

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

/// Builds and runs the test, giving back its report or the endpoint's failure.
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
        url.to_owned(),
        build.meta.run_at.clone(),
    );

    report.warnings.extend(build.meta.warnings.iter().cloned());
    report.warnings.extend(build.warnings.iter().cloned());

    if build.meta.world == "ISOLATED" {
        report.warnings.push(
            "@inject-into content: this test runs the script in the page's world (bay command connections can't \
             create isolated worlds); installed, it runs in an isolated world and can't see page globals"
                .to_owned(),
        );
    }

    let mark = random_hex(12);
    let initial_url = format!("about:blank#bay-script-test-{mark}");
    let (source, source_url, offset) = wrap(build, &mark);
    let body_lines =
        build.js.matches('\n').count() as i64 + if build.js.ends_with('\n') { 0 } else { 1 };
    let script_filename = build
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "script".to_owned());
    let location_regex = Regex::new(&format!("{}:(\\d+):(\\d+)", regex::escape(&source_url)))
        .expect("the location pattern compiles");
    let state = Arc::new(Mutex::new(RunState {
        report,
        map: SourceMap::new(build.sourcemap.as_ref(), offset as i64),
        script_filename,
        source_url: source_url.clone(),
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
                Err(error) => TestFailure::Message(format!("couldn't listen for termination signals: {error}")),
            });
        },
    };
    if let Err(error) = opened {
        let message = if endpoint.explicit {
            redact(&format!("can't connect to {} ({error})", endpoint.source))
        } else {
            NOT_REACHABLE.to_owned()
        };

        cdp.close().await;
        return Err(TestFailure::Message(message));
    }

    let pump_cdp = cdp.clone();
    let pump_state = state.clone();
    let pump = tokio::spawn(async move {
        loop {
            let event = pump_cdp.next_event().await;

            if event.get("closed").and_then(Value::as_bool) == Some(true) {
                break;
            }

            let Some(method) = event.get("method").and_then(Value::as_str) else {
                continue;
            };
            let params = event.get("params").cloned().unwrap_or_else(|| json!({}));
            let session = event.get("sessionId").and_then(Value::as_str);

            handle_event(&pump_state, &pump_cdp, method, &params, session);
        }
    });

    let mut target: Option<String> = None;
    let mut session: Option<String> = None;
    let mut script_id: Option<String> = None;
    let mut kept = false;

    let cancelled = AtomicBool::new(false);
    let acquiring = AtomicBool::new(false);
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
        let target_id = created
            .get("targetId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                CdpFailure::Cdp("Target.createTarget returned no targetId".to_owned())
            })?;
        target = Some(target_id.clone());
        acquiring.store(false, Ordering::SeqCst);
        state
            .lock()
            .expect("the run's state is never poisoned")
            .target_id = Some(target_id.clone());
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
        let session_id = attached
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                CdpFailure::Cdp("Target.attachToTarget returned no sessionId".to_owned())
            })?;
        session = Some(session_id.clone());
        acquiring.store(false, Ordering::SeqCst);
        if cancelled.load(Ordering::SeqCst) {
            return Ok(());
        }

        cdp.call("Runtime.enable", &json!({}), Some(&session_id), 15_000)
            .await?;
        cdp.call("Page.enable", &json!({}), Some(&session_id), 15_000)
            .await?;

        state
            .lock()
            .expect("the run's state is never poisoned")
            .top_session = Some(session_id.clone());

        acquiring.store(true, Ordering::SeqCst);
        let added = cdp
            .call(
                "Page.addScriptToEvaluateOnNewDocument",
                &json!({"source": source}),
                Some(&session_id),
                15_000,
            )
            .await?;
        script_id = added
            .get("identifier")
            .and_then(Value::as_str)
            .filter(|identifier| !identifier.is_empty())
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

        let navigated = cdp
            .call(
                "Page.navigate",
                &json!({"url": url}),
                Some(&session_id),
                RUN_TIMEOUT,
            )
            .await?;

        if let Some(error) = navigated
            .get("errorText")
            .and_then(Value::as_str)
            .filter(|error| !error.is_empty())
        {
            state
                .lock()
                .expect("the run's state is never poisoned")
                .report
                .error = Some(format!("couldn't open {url}: {error}"));

            return Ok::<(), CdpFailure>(());
        }

        let settled = wait_state(&cdp, &state, |state| state.top_settled, RUN_TIMEOUT).await?;

        if !settled {
            let mut state = state.lock().expect("the run's state is never poisoned");
            let unsettled = state.unsettled();

            state.report.error = Some(if unsettled > 0 {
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

        wait_state(&cdp, &state, |state| state.loaded, LOAD_GRACE).await?;

        let info = cdp
            .call(
                "Target.getTargetInfo",
                &json!({"targetId": target_id}),
                None,
                15_000,
            )
            .await
            .ok();

        if let Some(info) = info {
            let final_url = info
                .get("targetInfo")
                .and_then(|target| target.get("url"))
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty())
                .map(str::to_owned);

            state
                .lock()
                .expect("the run's state is never poisoned")
                .report
                .final_url = final_url;
        }

        let expect =
            listen_expect(&cdp, &session_id, options.expect.as_deref(), options.wait).await?;

        state
            .lock()
            .expect("the run's state is never poisoned")
            .report
            .expect = expect;

        if !build.meta.noframes {
            let counted = evaluate_plain(
                &cdp,
                &session_id,
                "document.querySelectorAll(\"iframe, frame\").length",
            )
            .await
            .unwrap_or(Value::Null);
            let frames = counted.as_i64().unwrap_or(0);
            let mut state = state.lock().expect("the run's state is never poisoned");
            let reported = state
                .report
                .frames
                .iter()
                .filter(|frame| !frame.top && (frame.state == "done" || frame.state == "skip"))
                .count() as i64;

            if frames > reported {
                state.report.warnings.push(format!(
                "{} of the page's {frames} iframes never reported back: they hadn't loaded, or they show \
                 an extension's or the browser's own page, which Bay's control connection never reaches (a \
                 --port test server does)",
                frames - reported
            ));
            }
        }

        if let Some(path) = &options.screenshot {
            let captured = capture_screenshot(&cdp, &session_id, path).await;
            let mut state = state.lock().expect("the run's state is never poisoned");

            match captured {
                Ok(path) => state.report.screenshot = Some(path),
                Err(warning) => state.report.warnings.push(warning),
            }
        }

        Ok::<(), CdpFailure>(())
    });
    let (steps_result, interrupted) = tokio::select! {
        result = &mut steps => (result, None),
        result = &mut interrupt => {
            cancelled.store(true, Ordering::SeqCst);
            // A registration already sent to Bay must finish so cleanup knows its target or script id.
            if acquiring.load(Ordering::SeqCst) {
                let _ = tokio::time::timeout(Duration::from_millis(CLEANUP_TIMEOUT), &mut steps).await;
            }
            (Ok(()), Some(result))
        },
    };
    drop(steps);
    let steps = steps_result;

    if let Some(interrupted) = interrupted {
        pump.abort();
        let _ = pump.await;
        // If creation's reply never arrived, identify only the tab this run asked Bay to create.
        if target.is_none()
            && !options.keep
            && let Ok(targets) = cdp
                .call("Target.getTargets", &json!({}), None, CLEANUP_TIMEOUT)
                .await
        {
            target = targets
                .get("targetInfos")
                .and_then(Value::as_array)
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
            Err(error) => {
                TestFailure::Message(format!("couldn't listen for termination signals: {error}"))
            }
        });
    }

    match steps {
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
            let _ = cdp.close().await;

            return Err(TestFailure::Message(if endpoint.explicit {
                redact(&format!("lost the connection to {}", endpoint.source))
            } else {
                NOT_REACHABLE.to_owned()
            }));
        }
        Err(CdpFailure::Cdp(message)) => {
            state
                .lock()
                .expect("the run's state is never poisoned")
                .report
                .error = Some(redact(&message));
        }
    }

    if options.keep {
        kept = true;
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
    let _ = cdp.close().await;

    let mut report = state
        .lock()
        .expect("the run's state is never poisoned")
        .report
        .clone();

    if kept {
        report.kept = target.clone();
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
        {
            let state = state.lock().expect("the run's state is never poisoned");

            if ready(&state) {
                return Ok(true);
            }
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

/// The report as the command prints it without `--json`.
pub fn format_report(report: &Report) -> String {
    let mut lines: Vec<String> = Vec::new();

    for warning in &report.warnings {
        lines.push(format!("warning: {warning}"));
    }

    lines.push(format!(
        "url: {}",
        report.final_url.as_deref().unwrap_or(&report.url)
    ));

    let top: Vec<&FrameResult> = report.frames.iter().filter(|frame| frame.top).collect();
    let sub: Vec<&FrameResult> = report.frames.iter().filter(|frame| !frame.top).collect();

    if let Some(last) = top.last() {
        if last.state == "skip" {
            lines.push(format!(
                "top frame: skipped ({})",
                last.detail.as_deref().unwrap_or("")
            ));
        } else if last.state == "start" {
            lines.push(format!(
                "top frame: ran at {}, but its first pass never finished",
                report.run_at
            ));
        } else {
            lines.push(format!("top frame: ran at {}", report.run_at));
        }
    } else if report.error.is_none() {
        lines.push("top frame: the script never ran".to_owned());
    }

    if !sub.is_empty() {
        let ran = sub.iter().filter(|frame| frame.state == "done").count();
        let skipped = sub.iter().filter(|frame| frame.state == "skip").count();

        lines.push(format!("iframes: ran in {ran}, skipped {skipped}"));
    }

    for entry in &report.console {
        let where_ = format!(
            "  ({}{})",
            entry.at,
            if entry.frame.is_some() {
                ", iframe"
            } else {
                ""
            }
        );

        lines.push(format!("console.{}: {}{}", entry.level, entry.text, where_));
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
        let expression = expect.expression.as_deref().unwrap_or("");

        if let Some(error) = &expect.error {
            lines.push(format!("expect: {expression} threw {error}"));
        } else {
            let val = if expect.was_undefined {
                "undefined".to_owned()
            } else {
                json_stringify(expect.value.as_ref().unwrap_or(&Value::Null))
            };
            let verdict = if expect.truthy { "truthy" } else { "falsy" };

            lines.push(format!(
                "expect: {expression} -> {} ({verdict})",
                clip_text(&val)
            ));
        }
    }

    if let Some(screenshot) = &report.screenshot {
        lines.push(format!("screenshot: {screenshot}"));
    }

    if let Some(kept) = &report.kept {
        lines.push(format!("kept the tab open (target {kept})"));
    }

    lines.push(if report.ok() {
        "ok".to_owned()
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
        return "the script didn't run on this page".to_owned();
    }

    if !report.exceptions.is_empty() {
        let count = report.exceptions.len();

        return format!(
            "{count} uncaught exception{}",
            if count > 1 { "s" } else { "" }
        );
    }

    if report.unsettled() > 0 {
        return "the script's first pass never finished in some frame (an endless loop?)"
            .to_owned();
    }

    "--expect wasn't truthy".to_owned()
}
