//! `bay mcp`: Bay as a Model Context Protocol server for coding agents (Claude Code, Codex, Cursor, VS Code).
//!
//! Mirrors apps/cli/src/mcp.ts: speaks MCP over stdio (JSON-RPC 2.0, one message a line) and drives Bay through the
//! same DevTools connection `bay exec` uses.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use clap::ValueEnum;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::browse::client::{BrowseClientOptions, send_command as send_browse_command};
use crate::browse::script_runner::run_script_capture;
use crate::browser::{Session, Tab};
use crate::control_client::ControlClient;
use crate::util::home_dir;

pub const PROTOCOL_VERSION: &str = "2025-06-18";

pub const MCP_DESCRIPTION: &str = "Bay as a high-leverage MCP server for coding agents backed by the warm browse daemon and native control socket.

  bay mcp serve [--agent AGENT]              speak MCP on stdin and stdout (what an agent runs)
  bay mcp install --agent AGENT [--dry-run]  add Bay to an agent's MCP servers, changing nothing else there
  bay mcp uninstall --agent AGENT            remove Bay from an agent's MCP servers
  bay mcp status                             show which agents have Bay MCP installed

Agents: claude-code, codex, cursor, vscode, opencode. Needs Settings › Extensions & Apps › Let the bay command control Bay,
and reaches only non-private windows and web pages.";

#[derive(Clone, Debug, Default)]
pub struct McpRuntimeContext {
    pub data_dir: Option<String>,
    pub ws: Option<String>,
    pub port: Option<i64>,
    pub session: Option<String>,
}

pub fn tools_list() -> Value {
    let tab_arg = json!({
        "type": "string",
        "description": "The tab's id from list_tabs; omitted, the tab the person is looking at."
    });

    json!([
        {
            "name": "browser_act",
            "description": "Fast persistent-session page automation backed by Bay's warm browse daemon. Supports snapshot (-i auto-diff, @eN refs, --with-screenshot), here, open, goto, click, fill, select, check, uncheck, fill-otp, edit-cell, drag, batch (coalesced forms & parallel reads), read (--fast/--scroll/--data), read-urls, query, form, links, vitals, perf, a11y, console, errors, issues, network, diff, pdf, flow.run, tools, tool.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cmd": { "type": "string", "description": "Browse daemon command (e.g. snapshot, here, click, fill, batch, read, read-urls, query, form, links, open, goto, close)." },
                    "params": { "type": "object", "description": "Command parameters object (e.g. { interactive: true } for snapshot, { selector: \"@e1\", value: \"hi\" } for fill, { steps: [...] } for batch)." },
                    "session": { "type": "string", "description": "Optional session name (defaults to 'mcp')." }
                },
                "required": ["cmd"]
            }
        },
        {
            "name": "browser_repl",
            "description": "Run TypeScript/JavaScript in a fast QuickJS runtime directly against Bay's warm browse daemon (`page.goto`, `page.snapshot`, `page.click`, `page.fill`, `page.read`, `page.readUrls`, `page.query`, `withTab`, `withTabs`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "TypeScript or JavaScript snippet to execute; the value of the last expression is returned." },
                    "session": { "type": "string", "description": "Optional session name (defaults to 'mcp')." }
                },
                "required": ["code"]
            }
        },
        {
            "name": "browser_control",
            "description": "Call any native Bay desktop control socket method in <2ms (`methods`, `workspace.get`, `apply`, `tabs.*`, `groups.*`, `spaces.*`, `windows.*`, `commands.list`, `commands.run`, `bookmarks.*`, `history.*`, `downloads.*`, `settings.*`, `shields.*`, `extensions.*`, `media.*`, `boosts.*`, `easels.*`, `live.*`, `sync.*`, `events.list`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": { "type": "string", "description": "Control RPC method name (call with 'methods' to discover the full catalog)." },
                    "params": { "type": "object", "description": "Optional JSON parameters object." }
                },
                "required": ["method"]
            }
        },
        {
            "name": "list_tabs",
            "description": "List Bay's open web page tabs: id, title, address, and which one the person is looking at.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "open_tab",
            "description": "Open an address in a new Bay tab, in the background unless asked, and wait for it to load.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "The address to open." },
                    "foreground": { "type": "boolean", "description": "Show the tab." }
                },
                "required": ["url"]
            }
        },
        {
            "name": "navigate",
            "description": "Load an address in a tab and wait for it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "The address." },
                    "tab": tab_arg
                },
                "required": ["url"]
            }
        },
        {
            "name": "read_page",
            "description": "A tab's title, address and visible text.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": tab_arg,
                    "max_chars": { "type": "number", "description": "At most this many characters (default 20000)." }
                }
            }
        },
        {
            "name": "click",
            "description": "Click the first element a CSS selector matches in a tab.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string", "description": "A CSS selector." },
                    "tab": tab_arg
                },
                "required": ["selector"]
            }
        },
        {
            "name": "type",
            "description": "Type text into the first field a CSS selector matches, optionally pressing Return after.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string", "description": "A CSS selector for the field." },
                    "text": { "type": "string", "description": "What to type." },
                    "submit": { "type": "boolean", "description": "Press Return after typing." },
                    "tab": tab_arg
                },
                "required": ["selector", "text"]
            }
        },
        {
            "name": "screenshot",
            "description": "A PNG of a tab's visible page.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tab": tab_arg
                }
            }
        }
    ])
}

fn text_content(value: String) -> Vec<Value> {
    vec![json!({"type": "text", "text": value})]
}

fn redact_result(value: &mut Value) {
    match value {
        Value::String(text) => *text = crate::redact::redact(text),
        Value::Array(values) => values.iter_mut().for_each(redact_result),
        Value::Object(values) => values.values_mut().for_each(redact_result),
        _ => {}
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the tools do with a tab.
pub trait McpTab: Send + Sync {
    fn target_id(&self) -> &str;
    fn title(&self) -> BoxFuture<'_, Result<String, String>>;
    fn url(&self) -> BoxFuture<'_, Result<String, String>>;
    fn evaluate(&self, expression: String) -> BoxFuture<'_, Result<Value, String>>;
    fn goto(&self, url: String) -> BoxFuture<'_, Result<(), String>>;
    fn click(&self, selector: String) -> BoxFuture<'_, Result<(), String>>;
    fn type_text(&self, selector: String, text: String) -> BoxFuture<'_, Result<(), String>>;
    fn press_key(&self, key: String) -> BoxFuture<'_, Result<(), String>>;
    fn send(
        &self,
        method: String,
        params: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>>;
}

/// What the tools act on: a connected `Session`.
pub trait McpBrowser: Send + Sync {
    fn page_tabs(
        &self,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Result<Vec<Arc<dyn McpTab>>, String>>;
    fn new_tab(
        &self,
        url: String,
        background: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn McpTab>, String>>;
    fn current_tab(
        &self,
        tabs: Vec<Arc<dyn McpTab>>,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Option<Arc<dyn McpTab>>>;
    fn active_target(&self) -> BoxFuture<'_, Option<Option<String>>>;
}

impl McpTab for Tab {
    fn target_id(&self) -> &str {
        &self.target_id
    }

    fn title(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move { self.title().await.map_err(|error| error.0) })
    }

    fn url(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move { self.url().await.map_err(|error| error.0) })
    }

    fn evaluate(&self, expression: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            self.evaluate(&expression, 15_000)
                .await
                .map_err(|error| error.0)
        })
    }

    fn goto(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.goto(&url).await.map_err(|error| error.0) })
    }

    fn click(&self, selector: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.click(&selector).await.map_err(|error| error.0) })
    }

    fn type_text(&self, selector: String, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.type_text(&selector, &text)
                .await
                .map_err(|error| error.0)
        })
    }

    fn press_key(&self, key: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.press_key(&key).await.map_err(|error| error.0) })
    }

    fn send(
        &self,
        method: String,
        params: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            self.send(&method, &params, timeout_ms)
                .await
                .map_err(|error| error.0)
        })
    }
}

/// Adapts `Arc<Session>` to `McpBrowser`.
pub struct SessionBrowser(pub Arc<Session>);

impl McpBrowser for SessionBrowser {
    fn page_tabs(
        &self,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Result<Vec<Arc<dyn McpTab>>, String>> {
        Box::pin(async move {
            let active_ref = active.as_ref().map(|inner| inner.as_deref());
            let tabs = self
                .0
                .page_tabs(active_ref)
                .await
                .map_err(|error| error.0)?;

            Ok(tabs.into_iter().map(|tab| tab as Arc<dyn McpTab>).collect())
        })
    }

    fn new_tab(
        &self,
        url: String,
        background: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn McpTab>, String>> {
        Box::pin(async move {
            let tab = self
                .0
                .new_tab(&url, background)
                .await
                .map_err(|error| error.0)?;

            Ok(tab as Arc<dyn McpTab>)
        })
    }

    fn current_tab(
        &self,
        tabs: Vec<Arc<dyn McpTab>>,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Option<Arc<dyn McpTab>>> {
        Box::pin(async move {
            let session_tabs: Vec<Arc<Tab>> = tabs
                .iter()
                .map(|tab| self.0.tab_for(tab.target_id()))
                .collect();
            let active_ref = active.as_ref().map(|inner| inner.as_deref());
            let current = self.0.current_tab(&session_tabs, active_ref).await?;

            tabs.into_iter()
                .find(|tab| tab.target_id() == current.target_id)
        })
    }

    fn active_target(&self) -> BoxFuture<'_, Option<Option<String>>> {
        Box::pin(async move { self.0.active_target().await })
    }
}

async fn tab_of(
    browser: &dyn McpBrowser,
    args: &Map<String, Value>,
) -> Result<Arc<dyn McpTab>, String> {
    if let Some(id) = args
        .get("tab")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        let tabs = browser.page_tabs(None).await?;

        return tabs
            .into_iter()
            .find(|tab| tab.target_id() == id)
            .ok_or_else(|| format!("no tab {id}; list_tabs gives the open ones"));
    }

    let active = browser.active_target().await;
    let tabs = browser.page_tabs(active.clone()).await?;

    browser.current_tab(tabs, active).await.ok_or_else(|| {
        "the person isn't on a web page; pass a tab from list_tabs, or open_tab".to_owned()
    })
}

fn string_arg<'a>(args: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{name} is required"))
}

/// Runs one MCP tool, returning its content array or an error message for the agent.
pub async fn call_tool(
    browser: &dyn McpBrowser,
    name: &str,
    args: &Map<String, Value>,
) -> Result<Vec<Value>, String> {
    match name {
        "list_tabs" => {
            let active = browser.active_target().await;
            let tabs = browser.page_tabs(active.clone()).await?;
            let current = browser.current_tab(tabs.clone(), active).await;
            let current_id = current.as_ref().map(|tab| tab.target_id().to_owned());

            // Fetch title + url concurrently across all tabs instead of O(2N) sequentially.
            let fetches = tabs.into_iter().map(|tab| {
                let is_current = current_id.as_deref() == Some(tab.target_id());
                async move {
                    let (title, url) = futures_util::future::join(tab.title(), tab.url()).await;
                    Ok::<Value, String>(json!({
                        "id": tab.target_id(),
                        "title": title?,
                        "url": url?,
                        "current": is_current,
                    }))
                }
            });
            let mut rows = Vec::new();
            for row in futures_util::future::join_all(fetches).await {
                rows.push(row?);
            }

            Ok(text_content(
                serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".to_owned()),
            ))
        }
        "open_tab" => {
            let url = string_arg(args, "url")?;
            let background = args.get("foreground").and_then(Value::as_bool) != Some(true);
            let tab = browser.new_tab(url.to_owned(), background).await?;

            Ok(text_content(
                json!({
                    "id": tab.target_id(),
                    "title": tab.title().await?,
                    "url": tab.url().await?,
                })
                .to_string(),
            ))
        }
        "navigate" => {
            let tab = tab_of(browser, args).await?;
            let url = string_arg(args, "url")?;
            tab.goto(url.to_owned()).await?;

            Ok(text_content(
                json!({
                    "id": tab.target_id(),
                    "title": tab.title().await?,
                    "url": tab.url().await?,
                })
                .to_string(),
            ))
        }
        "read_page" => {
            let tab = tab_of(browser, args).await?;
            let max = args
                .get("max_chars")
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value > 0.0)
                .map(|value| (value.floor() as usize).min(200_000))
                .unwrap_or(20_000);
            let body = tab
                .evaluate(format!(
                    "(() => (document.body ? document.body.innerText : \"\").slice(0, {max}))()"
                ))
                .await?;
            let body_text = body.as_str().unwrap_or("");
            let title = tab.title().await?;
            let url = tab.url().await?;

            Ok(text_content(format!("# {title}\n{url}\n\n{body_text}")))
        }
        "click" => {
            let tab = tab_of(browser, args).await?;
            let selector = string_arg(args, "selector")?;
            tab.click(selector.to_owned()).await?;

            Ok(text_content("clicked".to_owned()))
        }
        "type" => {
            let tab = tab_of(browser, args).await?;
            let selector = string_arg(args, "selector")?;
            let text = string_arg(args, "text")?;
            tab.type_text(selector.to_owned(), text.to_owned()).await?;

            if args.get("submit").and_then(Value::as_bool) == Some(true) {
                tab.press_key("Enter".to_owned()).await?;
            }

            Ok(text_content("typed".to_owned()))
        }
        "screenshot" => {
            let tab = tab_of(browser, args).await?;
            let reply = tab
                .send(
                    "Page.captureScreenshot".to_owned(),
                    json!({"format": "png"}),
                    30_000,
                )
                .await?;
            let data = reply
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(|| "Bay returned no image".to_owned())?;

            Ok(vec![json!({
                "type": "image",
                "data": data,
                "mimeType": "image/png",
            })])
        }
        other => Err(format!("no tool {other}")),
    }
}

fn valid_id(value: &Value) -> bool {
    value.is_string() || value.is_number()
}

/// Executes one of the 3 daemon/socket-backed composite MCP tools (`browser_act`,
/// `browser_repl`, `browser_control`). Returns `Some(...)` if handled.
pub async fn call_composite_tool(
    ctx: &McpRuntimeContext,
    name: &str,
    args: &Map<String, Value>,
) -> Option<Result<Vec<Value>, String>> {
    match name {
        "browser_act" => Some(
            async move {
                let cmd = string_arg(args, "cmd")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                let session = args
                    .get("session")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| ctx.session.clone())
                    .unwrap_or_else(|| "mcp".to_owned());
                let opts = BrowseClientOptions {
                    session: Some(session),
                    data_dir: ctx.data_dir.clone(),
                    ws: ctx.ws.clone(),
                    port: ctx.port,
                    idle_cdp_drop_secs: None,
                    idle_exit_secs: None,
                };
                let reply = send_browse_command(&opts, cmd, params, Duration::from_secs(30), true)
                    .await
                    .map_err(|e| e.to_string())?;
                if matches!(cmd, "snapshot" | "here" | "find")
                    && let Some(text) = reply.value.get("text").and_then(Value::as_str)
                {
                    return Ok(text_content(text.to_owned()));
                }
                if cmd == "read"
                    && let Some(content) = reply.value.get("content").and_then(Value::as_str)
                {
                    return Ok(text_content(content.to_owned()));
                }
                Ok(text_content(
                    serde_json::to_string_pretty(&reply.value)
                        .unwrap_or_else(|_| "null".to_owned()),
                ))
            }
            .await,
        ),
        "browser_repl" => Some(
            async move {
                let code = string_arg(args, "code")?.to_owned();
                let session = args
                    .get("session")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| ctx.session.clone())
                    .unwrap_or_else(|| "mcp".to_owned());
                let opts = BrowseClientOptions {
                    session: Some(session),
                    data_dir: ctx.data_dir.clone(),
                    ws: ctx.ws.clone(),
                    port: ctx.port,
                    idle_cdp_drop_secs: None,
                    idle_exit_secs: None,
                };
                let outcome = tokio::task::spawn_blocking(move || {
                    run_script_capture(&code, &opts, Duration::from_secs(30))
                })
                .await
                .map_err(|e| format!("script worker failed: {e}"))??;
                Ok(text_content(
                    serde_json::to_string_pretty(&outcome).unwrap_or_else(|_| "null".to_owned()),
                ))
            }
            .await,
        ),
        "browser_control" => Some(
            async move {
                let method = string_arg(args, "method")?;
                let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
                let mut client =
                    ControlClient::connect(ctx.data_dir.as_deref(), Duration::from_secs(10))
                        .await
                        .map_err(|e| e.to_string())?;
                let result = client
                    .call(method, params, Duration::from_secs(30))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(text_content(
                    serde_json::to_string_pretty(&result).unwrap_or_else(|_| "null".to_owned()),
                ))
            }
            .await,
        ),
        _ => None,
    }
}

/// The reply to one JSON-RPC line, or `None` for a notification. `connect` makes the browser on first use.
pub async fn handle_message<F, Fut>(line: &str, connect: F, version: &str) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Arc<dyn McpBrowser>, String>>,
{
    handle_message_with_context(line, connect, &McpRuntimeContext::default(), version).await
}

/// Same as `handle_message`, with runtime context for `browser_act`, `browser_repl`, and `browser_control`.
pub async fn handle_message_with_context<F, Fut>(
    line: &str,
    connect: F,
    ctx: &McpRuntimeContext,
    version: &str,
) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Arc<dyn McpBrowser>, String>>,
{
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32700, "message": "parse error" }
        }));
    };

    let Some(object) = message.as_object() else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32600, "message": "invalid request" }
        }));
    };

    let valid_jsonrpc = object.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
    let method = object.get("method").and_then(Value::as_str);
    let id = object.get("id");
    let params_valid = match object.get("params") {
        None => true,
        Some(value) => value.is_object(),
    };

    if !valid_jsonrpc || method.is_none() || id.is_some_and(|id| !valid_id(id)) || !params_valid {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32600, "message": "invalid request" }
        }));
    }

    let id = id.cloned()?;
    let method = method.expect("checked above");
    let params = object.get("params").and_then(Value::as_object);
    let reply = |mut result: Value| {
        // Redact values before serialization so masking never damages JSON-RPC framing or escaping.
        redact_result(&mut result);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })
    };

    match method {
        "initialize" => Some(reply(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "bay", "title": "Bay", "version": version }
        }))),
        "ping" => Some(reply(json!({}))),
        "tools/list" => Some(reply(json!({ "tools": tools_list() }))),
        "tools/call" => {
            let name = params
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let empty = Map::new();
            let args = params
                .and_then(|map| map.get("arguments"))
                .and_then(Value::as_object)
                .unwrap_or(&empty);

            if let Some(outcome) = call_composite_tool(ctx, name, args).await {
                return match outcome {
                    Ok(content) => Some(reply(json!({ "content": content }))),
                    Err(error) => Some(reply(json!({
                        "content": text_content(error),
                        "isError": true
                    }))),
                };
            }

            match connect().await {
                Ok(browser) => match call_tool(browser.as_ref(), name, args).await {
                    Ok(content) => Some(reply(json!({ "content": content }))),
                    Err(error) => Some(reply(json!({
                        "content": text_content(error),
                        "isError": true
                    }))),
                },
                Err(error) => Some(reply(json!({
                    "content": text_content(error),
                    "isError": true
                }))),
            }
        }
        other => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": crate::redact::redact(&format!("no method {other}")) }
        })),
    }
}

/// Serves MCP on stdin and stdout until stdin closes. Bay is reached on the first tool call, and again if it goes.
pub async fn serve_mcp<F, Fut>(connect_session: F, version: &str) -> i32
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Arc<Session>, String>>,
{
    serve_mcp_with_context(connect_session, McpRuntimeContext::default(), version).await
}

pub async fn serve_mcp_with_context<F, Fut>(
    mut connect_session: F,
    ctx: McpRuntimeContext,
    version: &str,
) -> i32
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Arc<Session>, String>>,
{
    let session = Arc::new(tokio::sync::Mutex::new(None::<Arc<Session>>));
    let stdin = BufReader::new(tokio::io::stdin());
    let mut lines = stdin.lines();
    let mut stdout = tokio::io::stdout();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            continue;
        }

        let reply = handle_message_with_context(
            trimmed,
            || async {
                let mut guard = session.lock().await;

                if guard
                    .as_ref()
                    .is_some_and(|existing| existing.cdp.is_closed())
                {
                    *guard = None;
                }

                if let Some(existing) = guard.as_ref() {
                    return Ok(
                        Arc::new(SessionBrowser(Arc::clone(existing))) as Arc<dyn McpBrowser>
                    );
                }

                let connected = connect_session().await?;
                *guard = Some(Arc::clone(&connected));
                Ok(Arc::new(SessionBrowser(connected)) as Arc<dyn McpBrowser>)
            },
            &ctx,
            version,
        )
        .await;

        if let Some(reply) = reply {
            let encoded = format!("{reply}\n");

            if stdout.write_all(encoded.as_bytes()).await.is_err() {
                break;
            }

            let _ = stdout.flush().await;
        }
    }

    if let Some(session) = session.lock().await.take() {
        session.close().await;
    }

    0
}

// MARK: Installing into agents

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum McpAgent {
    #[value(name = "claude-code")]
    ClaudeCode,
    Codex,
    Cursor,
    Vscode,
    Opencode,
}

impl McpAgent {
    pub const ALL: [Self; 5] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::Vscode,
        Self::Opencode,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Vscode => "vscode",
            Self::Opencode => "opencode",
        }
    }
}

fn entry(agent: McpAgent) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("command".to_owned(), json!("bay"));
    map.insert(
        "args".to_owned(),
        json!(["mcp", "serve", "--agent", agent.as_str()]),
    );
    map
}

fn vscode_config(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home.join("Library/Application Support/Code/User/mcp.json")
    }

    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"));

        base.join("Code/User/mcp.json")
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        home.join(".config/Code/User/mcp.json")
    }
}

/// Where each agent keeps its MCP servers, for the person at `home`.
pub fn mcp_config_path(agent: McpAgent, home: &Path) -> PathBuf {
    match agent {
        McpAgent::ClaudeCode => home.join(".claude.json"),
        McpAgent::Codex => home.join(".codex/config.toml"),
        McpAgent::Cursor => home.join(".cursor/mcp.json"),
        McpAgent::Vscode => vscode_config(home),
        McpAgent::Opencode => home.join(".config/opencode/opencode.json"),
    }
}

/// A JSON config with Bay's entry set under `key`, everything else as it was.
pub fn with_json_entry(
    existing: &str,
    key: &str,
    entry_value: Map<String, Value>,
) -> Result<String, String> {
    let parsed: Value = if existing.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(existing).map_err(|error| error.to_string())?
    };

    let mut config = parsed
        .as_object()
        .cloned()
        .ok_or_else(|| "The MCP config must be a JSON object".to_owned())?;
    let mut servers = match config.get(key) {
        None => Map::new(),
        Some(Value::Object(servers)) => servers.clone(),
        Some(_) => return Err(format!("{key} must be a JSON object")),
    };

    servers.insert("bay".to_owned(), Value::Object(entry_value));
    config.insert(key.to_owned(), Value::Object(servers));

    let formatted =
        serde_json::to_string_pretty(&Value::Object(config)).map_err(|error| error.to_string())?;

    Ok(format!("{formatted}\n"))
}

/// Replaces Codex's Bay server without interpreting TOML headers as ordinary lines.
pub fn with_toml_entry(existing: &str, agent: McpAgent) -> Result<String, String> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};

    let mut config = existing
        .parse::<DocumentMut>()
        .map_err(|error| error.to_string())?;
    let servers = config
        .entry("mcp_servers")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_like_mut()
        .ok_or_else(|| "mcp_servers must be a TOML table".to_owned())?;
    let mut bay = Table::new();
    bay.insert("command", value("bay"));
    let args: Array = ["mcp", "serve", "--agent", agent.as_str()]
        .into_iter()
        .collect();
    bay.insert("args", value(args));
    servers.insert("bay", Item::Table(bay));
    let updated = config.to_string();
    updated
        .parse::<DocumentMut>()
        .map_err(|error| error.to_string())?;
    Ok(updated)
}

/// Adds Bay to an agent's MCP servers; returns the file's path.
pub fn install_mcp(agent: McpAgent, home: Option<&Path>) -> Result<PathBuf, String> {
    install_mcp_options(agent, home, false).map(|(path, _)| path)
}

/// Adds Bay to an agent's MCP servers (or previews the updated config when `dry_run` is true).
pub fn install_mcp_options(
    agent: McpAgent,
    home: Option<&Path>,
    dry_run: bool,
) -> Result<(PathBuf, String), String> {
    let home_owned;
    let home = match home {
        Some(home) => home,
        None => {
            home_owned = home_dir();
            &home_owned
        }
    };
    let path = mcp_config_path(agent, home);
    let existing = if path.exists() {
        std::fs::read_to_string(&path).map_err(|error| error.to_string())?
    } else {
        String::new()
    };

    let next = match agent {
        McpAgent::Codex => with_toml_entry(&existing, agent)?,
        McpAgent::Vscode => {
            let mut value = entry(agent);
            value.insert("type".to_owned(), json!("stdio"));
            with_json_entry(&existing, "servers", value)?
        }
        McpAgent::ClaudeCode => {
            let mut value = entry(agent);
            value.insert("type".to_owned(), json!("stdio"));
            with_json_entry(&existing, "mcpServers", value)?
        }
        McpAgent::Cursor => with_json_entry(&existing, "mcpServers", entry(agent))?,
        McpAgent::Opencode => {
            let mut value = Map::new();
            value.insert("type".to_owned(), json!("local"));
            value.insert(
                "command".to_owned(),
                json!(["bay", "mcp", "serve", "--agent", agent.as_str()]),
            );
            with_json_entry(&existing, "mcp", value)?
        }
    };

    if !dry_run {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, &next).map_err(|error| error.to_string())?;
    }

    Ok((path, next))
}

/// Removes Bay from an agent's MCP servers while preserving every other entry.
pub fn uninstall_mcp(
    agent: McpAgent,
    home: Option<&Path>,
    dry_run: bool,
) -> Result<(PathBuf, bool), String> {
    let home_owned;
    let home = match home {
        Some(home) => home,
        None => {
            home_owned = home_dir();
            &home_owned
        }
    };
    let path = mcp_config_path(agent, home);
    if !path.exists() {
        return Ok((path, false));
    }
    let existing = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let (next, removed) = match agent {
        McpAgent::Codex => {
            let mut doc = existing
                .parse::<toml_edit::DocumentMut>()
                .map_err(|e| e.to_string())?;
            let removed = doc
                .get_mut("mcp_servers")
                .and_then(|item| item.as_table_like_mut())
                .and_then(|tbl| tbl.remove("bay"))
                .is_some();
            (doc.to_string(), removed)
        }
        _ => {
            let key = match agent {
                McpAgent::Vscode => "servers",
                McpAgent::Opencode => "mcp",
                _ => "mcpServers",
            };
            let mut parsed: Value = serde_json::from_str(&existing).map_err(|e| e.to_string())?;
            let removed = parsed
                .as_object_mut()
                .and_then(|o| o.get_mut(key))
                .and_then(Value::as_object_mut)
                .and_then(|s| s.remove("bay"))
                .is_some();
            let formatted = serde_json::to_string_pretty(&parsed).map_err(|e| e.to_string())?;
            (format!("{formatted}\n"), removed)
        }
    };
    if removed && !dry_run {
        std::fs::write(&path, next).map_err(|e| e.to_string())?;
    }
    Ok((path, removed))
}

/// Reports whether Bay MCP is currently installed in each supported coding agent's config.
pub fn status_mcp(home: Option<&Path>) -> Value {
    let home_owned;
    let home = match home {
        Some(home) => home,
        None => {
            home_owned = home_dir();
            &home_owned
        }
    };
    let mut rows = Vec::new();
    for agent in McpAgent::ALL {
        let path = mcp_config_path(agent, home);
        let installed = std::fs::read_to_string(&path)
            .ok()
            .is_some_and(|text| match agent {
                McpAgent::Codex => text
                    .parse::<toml_edit::DocumentMut>()
                    .ok()
                    .and_then(|d| {
                        d.get("mcp_servers")?
                            .as_table_like()?
                            .get("bay")
                            .map(|_| true)
                    })
                    .unwrap_or(false),
                _ => {
                    let key = match agent {
                        McpAgent::Vscode => "servers",
                        McpAgent::Opencode => "mcp",
                        _ => "mcpServers",
                    };
                    serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v.get(key)?.get("bay").map(|_| true))
                        .unwrap_or(false)
                }
            });
        rows.push(json!({
            "agent": agent.as_str(),
            "installed": installed,
            "path": path.to_string_lossy(),
        }));
    }
    json!({ "agents": rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeTab {
        id: String,
        title: String,
        url: String,
        log: Mutex<Vec<String>>,
    }

    impl FakeTab {
        fn new(id: &str, title: &str, url: &str) -> Arc<Self> {
            Arc::new(Self {
                id: id.to_owned(),
                title: title.to_owned(),
                url: url.to_owned(),
                log: Mutex::new(Vec::new()),
            })
        }
    }

    impl McpTab for FakeTab {
        fn target_id(&self) -> &str {
            &self.id
        }

        fn title(&self) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async move { Ok(self.title.clone()) })
        }

        fn url(&self) -> BoxFuture<'_, Result<String, String>> {
            Box::pin(async move { Ok(self.url.clone()) })
        }

        fn evaluate(&self, _expression: String) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async { Ok(json!("Hello from the page")) })
        }

        fn goto(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("goto {url}"));
                Ok(())
            })
        }

        fn click(&self, selector: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("click {selector}"));
                Ok(())
            })
        }

        fn type_text(&self, selector: String, text: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("type {selector} {text}"));
                Ok(())
            })
        }

        fn press_key(&self, key: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("key {key}"));
                Ok(())
            })
        }

        fn send(
            &self,
            _method: String,
            _params: Value,
            _timeout_ms: u64,
        ) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async { Ok(json!({"data": "UE5H"})) })
        }
    }

    struct FakeBrowser {
        a: Arc<FakeTab>,
        b: Arc<FakeTab>,
    }

    impl FakeBrowser {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                a: FakeTab::new("A", "First", "https://a.example/"),
                b: FakeTab::new("B", "Second", "https://b.example/"),
            })
        }
    }

    impl McpBrowser for FakeBrowser {
        fn page_tabs(
            &self,
            _active: Option<Option<String>>,
        ) -> BoxFuture<'_, Result<Vec<Arc<dyn McpTab>>, String>> {
            Box::pin(async move {
                Ok(vec![
                    self.a.clone() as Arc<dyn McpTab>,
                    self.b.clone() as Arc<dyn McpTab>,
                ])
            })
        }

        fn new_tab(
            &self,
            url: String,
            _background: bool,
        ) -> BoxFuture<'_, Result<Arc<dyn McpTab>, String>> {
            Box::pin(async move { Ok(FakeTab::new("C", "New", &url) as Arc<dyn McpTab>) })
        }

        fn current_tab(
            &self,
            tabs: Vec<Arc<dyn McpTab>>,
            active: Option<Option<String>>,
        ) -> BoxFuture<'_, Option<Arc<dyn McpTab>>> {
            Box::pin(async move {
                let target = active??;
                tabs.into_iter().find(|tab| tab.target_id() == target)
            })
        }

        fn active_target(&self) -> BoxFuture<'_, Option<Option<String>>> {
            Box::pin(async { Some(Some("B".to_owned())) })
        }
    }

    #[tokio::test]
    async fn protocol_initialize_list_notifications_and_errors() {
        let connect = || async { Ok(FakeBrowser::new() as Arc<dyn McpBrowser>) };

        let init = handle_message(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}).to_string(),
            connect,
            "1.2.3",
        )
        .await
        .unwrap();
        assert_eq!(
            init,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "bay", "title": "Bay", "version": "1.2.3" }
                }
            })
        );

        let list = handle_message(
            &json!({"jsonrpc": "2.0", "id": "x", "method": "tools/list"}).to_string(),
            connect,
            "1",
        )
        .await
        .unwrap();
        assert_eq!(list["result"], json!({ "tools": tools_list() }));

        assert!(
            handle_message(
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
                connect,
                "1",
            )
            .await
            .is_none()
        );

        let parse_err = handle_message("{not json", connect, "1").await.unwrap();
        assert_eq!(parse_err["error"]["code"], -32700);

        let no_method = handle_message(
            &json!({"jsonrpc": "2.0", "id": 2, "method": "nope"}).to_string(),
            connect,
            "1",
        )
        .await
        .unwrap();
        assert_eq!(no_method["error"]["code"], -32601);

        let tool_err = handle_message(
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "click", "arguments": {}}})
                .to_string(),
            connect,
            "1",
        )
        .await
        .unwrap();
        assert_eq!(
            tool_err["result"],
            json!({"content": [{"type": "text", "text": "selector is required"}], "isError": true})
        );
    }

    #[tokio::test]
    async fn tools_list_and_act_on_current_or_named_tab() {
        let browser = FakeBrowser::new();
        let empty = Map::new();
        let listed = call_tool(browser.as_ref(), "list_tabs", &empty)
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(listed[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            parsed,
            json!([
                {"id": "A", "title": "First", "url": "https://a.example/", "current": false},
                {"id": "B", "title": "Second", "url": "https://b.example/", "current": true},
            ])
        );

        call_tool(
            browser.as_ref(),
            "type",
            json!({"selector": "#q", "text": "bay", "submit": true})
                .as_object()
                .unwrap(),
        )
        .await
        .unwrap();
        call_tool(
            browser.as_ref(),
            "click",
            json!({"selector": "button", "tab": "A"})
                .as_object()
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(
            *browser.b.log.lock().unwrap(),
            vec!["type #q bay".to_owned(), "key Enter".to_owned()]
        );
        assert_eq!(
            *browser.a.log.lock().unwrap(),
            vec!["click button".to_owned()]
        );

        let err = call_tool(
            browser.as_ref(),
            "click",
            json!({"selector": "x", "tab": "Z"}).as_object().unwrap(),
        )
        .await
        .unwrap_err();
        assert!(err.contains("no tab Z"));

        let page = call_tool(browser.as_ref(), "read_page", &empty)
            .await
            .unwrap();
        assert_eq!(
            page,
            vec![
                json!({"type": "text", "text": "# Second\nhttps://b.example/\n\nHello from the page"})
            ]
        );

        let shot = call_tool(browser.as_ref(), "screenshot", &empty)
            .await
            .unwrap();
        assert_eq!(
            shot,
            vec![json!({"type": "image", "data": "UE5H", "mimeType": "image/png"})]
        );
    }

    #[test]
    fn codex_install_replaces_commented_quoted_and_inline_bay_tables() {
        for old in [
            "# keep this comment\nmodel = 'fixture'\n[mcp_servers.bay] # previous server\ncommand = 'old'\n[mcp_servers.other]\ncommand = 'keep'\n",
            "# keep this comment\nmodel = 'fixture'\n[mcp_servers.\"bay\"]\ncommand = 'old'\n[mcp_servers.other]\ncommand = 'keep'\n",
            "# keep this comment\nmodel = 'fixture'\nmcp_servers = { bay = { command = 'old' }, other = { command = 'keep' } }\n",
        ] {
            let updated = with_toml_entry(old, McpAgent::Codex).unwrap();
            let doc = updated.parse::<toml_edit::DocumentMut>().unwrap();
            assert_eq!(doc["mcp_servers"]["bay"]["command"].as_str(), Some("bay"));
            assert_eq!(
                doc["mcp_servers"]["other"]["command"].as_str(),
                Some("keep")
            );
            assert_eq!(doc["model"].as_str(), Some("fixture"));
            assert!(updated.contains("# keep this comment"));
        }
    }

    #[tokio::test]
    async fn tool_results_and_errors_redact_registered_tokens_without_breaking_json() {
        const SECRET: &str = "fixture-mcp-control-token-6d2e";
        crate::redact::add_secret(SECRET);
        let request = json!({"jsonrpc":"2.0", "id":"fixture-id", "method":"tools/call", "params":{"name":"list_tabs"}}).to_string();
        let browser: Arc<dyn McpBrowser> = Arc::new(FakeBrowser {
            a: FakeTab::new(
                "A",
                SECRET,
                &format!("https://a.example/?token={SECRET}&keep=yes"),
            ),
            b: FakeTab::new("B", "Second", "https://b.example/"),
        });
        let success = handle_message(&request, || async { Ok(browser) }, "fixture")
            .await
            .unwrap();
        let failure = handle_message(
            &request,
            || async {
                Err::<Arc<dyn McpBrowser>, _>(format!(
                    "couldn't open \"https://example.test/?token={SECRET}\"\n{SECRET}"
                ))
            },
            "fixture",
        )
        .await
        .unwrap();
        for reply in [success, failure] {
            let encoded = reply.to_string();
            assert!(!encoded.contains(SECRET));
            assert!(encoded.contains("***"));
            assert_eq!(
                serde_json::from_str::<Value>(&encoded).unwrap()["id"],
                "fixture-id"
            );
        }
    }

    #[test]
    fn codex_install_preserves_an_invalid_or_incompatible_config() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".codex");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("config.toml");
        for old in ["[mcp_servers.bay\ncommand = 'old'\n", "mcp_servers = 3\n"] {
            std::fs::write(&path, old).unwrap();
            assert!(install_mcp(McpAgent::Codex, Some(home.path())).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        }
    }

    #[test]
    fn json_install_preserves_an_invalid_config_shape() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".cursor");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("mcp.json");
        for old in [
            "[]",
            "null",
            r#"{"mcpServers": ["existing"], "keep": true}"#,
        ] {
            std::fs::write(&path, old).unwrap();
            assert!(install_mcp(McpAgent::Cursor, Some(home.path())).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        }
    }

    #[test]
    fn installing_updates_json_and_toml_preserving_other_entries() {
        let before = json!({
            "theme": "dark",
            "mcpServers": { "other": { "command": "x" }, "bay": { "command": "old" } }
        })
        .to_string();
        let mut entry = Map::new();
        entry.insert("command".to_owned(), json!("bay"));
        entry.insert("args".to_owned(), json!(["mcp", "serve"]));
        let updated: Value =
            serde_json::from_str(&with_json_entry(&before, "mcpServers", entry).unwrap()).unwrap();
        assert_eq!(
            updated,
            json!({
                "theme": "dark",
                "mcpServers": { "other": { "command": "x" }, "bay": { "command": "bay", "args": ["mcp", "serve"] } }
            })
        );

        let toml_before = "model = \"o3\"\n\n[mcp_servers.bay]\ncommand = \"old\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let edited = with_toml_entry(toml_before, McpAgent::Codex).unwrap();
        let edited = edited.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(edited["model"].as_str(), Some("o3"));
        assert_eq!(
            edited["mcp_servers"]["other"]["command"].as_str(),
            Some("x")
        );
        assert_eq!(
            edited["mcp_servers"]["bay"]["command"].as_str(),
            Some("bay")
        );
        assert_eq!(
            with_toml_entry("", McpAgent::Codex).unwrap(),
            "[mcp_servers.bay]\ncommand = \"bay\"\nargs = [\"mcp\", \"serve\", \"--agent\", \"codex\"]\n"
        );

        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".cursor")).unwrap();
        std::fs::write(
            home.path().join(".cursor/mcp.json"),
            r#"{"mcpServers":{"keep":{"command":"k"}}}"#,
        )
        .unwrap();
        assert_eq!(
            install_mcp(McpAgent::Cursor, Some(home.path())).unwrap(),
            mcp_config_path(McpAgent::Cursor, home.path())
        );
        let cursor: Value = serde_json::from_str(
            &std::fs::read_to_string(home.path().join(".cursor/mcp.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cursor["mcpServers"]["keep"], json!({"command": "k"}));

        install_mcp(McpAgent::ClaudeCode, Some(home.path())).unwrap();
        let claude: Value = serde_json::from_str(
            &std::fs::read_to_string(home.path().join(".claude.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            claude["mcpServers"]["bay"],
            json!({"type": "stdio", "command": "bay", "args": ["mcp", "serve", "--agent", "claude-code"]})
        );

        install_mcp(McpAgent::Codex, Some(home.path())).unwrap();
        assert!(
            std::fs::read_to_string(home.path().join(".codex/config.toml"))
                .unwrap()
                .contains("[mcp_servers.bay]")
        );

        // OpenCode install, status, dry-run, and uninstall.
        let (oc_path, preview) =
            install_mcp_options(McpAgent::Opencode, Some(home.path()), true).unwrap();
        assert!(!oc_path.exists(), "dry-run must not write config");
        assert!(preview.contains("\"bay\""));
        install_mcp(McpAgent::Opencode, Some(home.path())).unwrap();
        let st = status_mcp(Some(home.path()));
        let oc_row = st["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["agent"] == "opencode")
            .unwrap();
        assert_eq!(oc_row["installed"], json!(true));

        let (_, removed) = uninstall_mcp(McpAgent::Opencode, Some(home.path()), false).unwrap();
        assert!(removed);
        let st_after = status_mcp(Some(home.path()));
        let oc_after = st_after["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["agent"] == "opencode")
            .unwrap();
        assert_eq!(oc_after["installed"], json!(false));

        // Composite tools are present at the front of tools_list().
        let tools = tools_list();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(
            &names[..3],
            &["browser_act", "browser_repl", "browser_control"]
        );
    }
}
