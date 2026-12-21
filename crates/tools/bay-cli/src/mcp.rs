//! `bay mcp`: Bay as a Model Context Protocol server for coding agents (Claude Code, Codex, Cursor, VS Code).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use clap::ValueEnum;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::browser::{Session, Tab};
use crate::util::home_dir;

pub const PROTOCOL_VERSION: &str = "2025-06-18";

pub const MCP_DESCRIPTION: &str = "Bay as an MCP server for coding agents: list, open and read tabs, click, type and take screenshots.

  bay mcp serve [--agent AGENT]     speak MCP on stdin and stdout (what an agent runs)
  bay mcp install --agent AGENT     add Bay to an agent's MCP servers, changing nothing else there

Agents: claude-code, codex, cursor, vscode. Needs Settings › Advanced › Let the bay command control Bay, as bay exec does,
and reaches only web page tabs, never private windows. With --agent (what install writes), Bay asks you the
first time whether the agent may use it and in which spaces; Settings › Advanced changes or takes that back.";

fn tool_def(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    let mut schema = json!({ "type": "object", "properties": props });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    json!({ "name": name, "description": description, "inputSchema": schema })
}

pub fn tools_list() -> Value {
    let tab = json!({
        "type": "string",
        "description": "The tab's id from list_tabs; omitted, the tab the person is looking at."
    });
    json!([
        tool_def(
            "list_tabs",
            "List Bay's open web page tabs: id, title, address, and which one the person is looking at.",
            json!({}),
            &[]
        ),
        tool_def(
            "open_tab",
            "Open an address in a new Bay tab, in the background unless asked, and wait for it to load.",
            json!({
                "url": { "type": "string", "description": "The address to open." },
                "foreground": { "type": "boolean", "description": "Show the tab." }
            }),
            &["url"]
        ),
        tool_def(
            "navigate",
            "Load an address in a tab and wait for it.",
            json!({
                "url": { "type": "string", "description": "The address." },
                "tab": tab
            }),
            &["url"]
        ),
        tool_def(
            "read_page",
            "A tab's title, address and visible text.",
            json!({
                "tab": tab,
                "max_chars": { "type": "number", "description": "At most this many characters (default 20000)." }
            }),
            &[]
        ),
        tool_def(
            "click",
            "Click the first element a CSS selector matches in a tab.",
            json!({
                "selector": { "type": "string", "description": "A CSS selector." },
                "tab": tab
            }),
            &["selector"]
        ),
        tool_def(
            "type",
            "Type text into the first field a CSS selector matches, optionally pressing Return after.",
            json!({
                "selector": { "type": "string", "description": "A CSS selector for the field." },
                "text": { "type": "string", "description": "What to type." },
                "submit": { "type": "boolean", "description": "Press Return after typing." },
                "tab": tab
            }),
            &["selector", "text"]
        ),
        tool_def(
            "screenshot",
            "A PNG of a tab's visible page.",
            json!({ "tab": tab }),
            &[]
        ),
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
        Box::pin(async move { self.title().await.map_err(|e| e.0) })
    }
    fn url(&self) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async move { self.url().await.map_err(|e| e.0) })
    }
    fn evaluate(&self, expression: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.evaluate(&expression, 15_000).await.map_err(|e| e.0) })
    }
    fn goto(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.goto(&url).await.map_err(|e| e.0) })
    }
    fn click(&self, selector: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.click(&selector).await.map_err(|e| e.0) })
    }
    fn type_text(&self, selector: String, text: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.type_text(&selector, &text).await.map_err(|e| e.0) })
    }
    fn press_key(&self, key: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.press_key(&key).await.map_err(|e| e.0) })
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
                .map_err(|e| e.0)
        })
    }
}

pub struct SessionBrowser(pub Arc<Session>);

impl McpBrowser for SessionBrowser {
    fn page_tabs(
        &self,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Result<Vec<Arc<dyn McpTab>>, String>> {
        Box::pin(async move {
            let tabs = self
                .0
                .page_tabs(active.as_ref().map(|i| i.as_deref()))
                .await
                .map_err(|e| e.0)?;
            Ok(tabs.into_iter().map(|t| t as Arc<dyn McpTab>).collect())
        })
    }
    fn new_tab(
        &self,
        url: String,
        background: bool,
    ) -> BoxFuture<'_, Result<Arc<dyn McpTab>, String>> {
        Box::pin(async move {
            Ok(self.0.new_tab(&url, background).await.map_err(|e| e.0)? as Arc<dyn McpTab>)
        })
    }
    fn current_tab(
        &self,
        tabs: Vec<Arc<dyn McpTab>>,
        active: Option<Option<String>>,
    ) -> BoxFuture<'_, Option<Arc<dyn McpTab>>> {
        Box::pin(async move {
            let session_tabs: Vec<Arc<Tab>> =
                tabs.iter().map(|t| self.0.tab_for(t.target_id())).collect();
            let current = self
                .0
                .current_tab(&session_tabs, active.as_ref().map(|i| i.as_deref()))
                .await?;
            tabs.into_iter()
                .find(|t| t.target_id() == current.target_id)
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
        .filter(|s| !s.is_empty())
    {
        return browser
            .page_tabs(None)
            .await?
            .into_iter()
            .find(|t| t.target_id() == id)
            .ok_or_else(|| format!("no tab {id}; list_tabs gives the open ones"));
    }
    let active = browser.active_target().await;
    let tabs = browser.page_tabs(active.clone()).await?;
    browser.current_tab(tabs, active).await.ok_or_else(|| {
        "the person isn't on a web page; pass a tab from list_tabs, or open_tab".into()
    })
}

fn string_arg<'a>(args: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{name} is required"))
}

async fn tab_summary(tab: &dyn McpTab) -> Result<Vec<Value>, String> {
    Ok(text_content(
        json!({ "id": tab.target_id(), "title": tab.title().await?, "url": tab.url().await? })
            .to_string(),
    ))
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
            let current_id = browser
                .current_tab(tabs.clone(), active)
                .await
                .map(|t| t.target_id().to_owned());
            let mut rows = Vec::with_capacity(tabs.len());
            for tab in tabs {
                rows.push(json!({
                    "id": tab.target_id(),
                    "title": tab.title().await?,
                    "url": tab.url().await?,
                    "current": current_id.as_deref() == Some(tab.target_id()),
                }));
            }
            Ok(text_content(
                serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into()),
            ))
        }
        "open_tab" => {
            let url = string_arg(args, "url")?;
            let background = args.get("foreground").and_then(Value::as_bool) != Some(true);
            let tab = browser.new_tab(url.to_owned(), background).await?;
            tab_summary(tab.as_ref()).await
        }
        "navigate" => {
            let tab = tab_of(browser, args).await?;
            tab.goto(string_arg(args, "url")?.to_owned()).await?;
            tab_summary(tab.as_ref()).await
        }
        "read_page" => {
            let tab = tab_of(browser, args).await?;
            let max = args
                .get("max_chars")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| (v.floor() as usize).min(200_000))
                .unwrap_or(20_000);
            let body = tab
                .evaluate(format!(
                    "(() => (document.body ? document.body.innerText : \"\").slice(0, {max}))()"
                ))
                .await?;
            Ok(text_content(format!(
                "# {}\n{}\n\n{}",
                tab.title().await?,
                tab.url().await?,
                body.as_str().unwrap_or("")
            )))
        }
        "click" => {
            let tab = tab_of(browser, args).await?;
            tab.click(string_arg(args, "selector")?.to_owned()).await?;
            Ok(text_content("clicked".into()))
        }
        "type" => {
            let tab = tab_of(browser, args).await?;
            let selector = string_arg(args, "selector")?;
            let text = string_arg(args, "text")?;
            tab.type_text(selector.to_owned(), text.to_owned()).await?;
            if args.get("submit").and_then(Value::as_bool) == Some(true) {
                tab.press_key("Enter".into()).await?;
            }
            Ok(text_content("typed".into()))
        }
        "screenshot" => {
            let tab = tab_of(browser, args).await?;
            let reply = tab
                .send(
                    "Page.captureScreenshot".into(),
                    json!({"format": "png"}),
                    30_000,
                )
                .await?;
            let data = reply
                .get("data")
                .and_then(Value::as_str)
                .ok_or("Bay returned no image")?;
            Ok(vec![
                json!({ "type": "image", "data": data, "mimeType": "image/png" }),
            ])
        }
        other => Err(format!("no tool {other}")),
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The reply to one JSON-RPC line, or `None` for a notification. `connect` makes the browser on first use.
pub async fn handle_message<F, Fut>(line: &str, connect: F, version: &str) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Arc<dyn McpBrowser>, String>>,
{
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(rpc_error(Value::Null, -32700, "parse error"));
    };
    let Some(obj) = message.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "invalid request"));
    };
    let method = obj.get("method").and_then(Value::as_str);
    let id = obj.get("id");
    let valid_params = obj.get("params").is_none_or(Value::is_object);
    let valid_id = id.is_none_or(|v| v.is_string() || v.is_number());
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || method.is_none()
        || !valid_id
        || !valid_params
    {
        return Some(rpc_error(Value::Null, -32600, "invalid request"));
    }

    let id = id.cloned()?;
    let method = method.expect("checked above");
    let params = obj.get("params").and_then(Value::as_object);
    let reply = |mut result: Value| {
        redact_result(&mut result);
        json!({ "jsonrpc": "2.0", "id": id, "result": result })
    };

    Some(match method {
        "initialize" => reply(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "bay", "title": "Bay", "version": version }
        })),
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({ "tools": tools_list() })),
        "tools/call" => {
            let name = params
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let empty = Map::new();
            let args = params
                .and_then(|m| m.get("arguments"))
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            let outcome = match connect().await {
                Ok(browser) => call_tool(browser.as_ref(), name, args).await,
                Err(error) => Err(error),
            };
            match outcome {
                Ok(content) => reply(json!({ "content": content })),
                Err(error) => reply(json!({ "content": text_content(error), "isError": true })),
            }
        }
        other => rpc_error(
            id,
            -32601,
            &crate::redact::redact(&format!("no method {other}")),
        ),
    })
}

/// Serves MCP on stdin and stdout until stdin closes. Bay is reached on the first tool call, and again if it goes.
pub async fn serve_mcp<F, Fut>(mut connect_session: F, version: &str) -> i32
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Arc<Session>, String>>,
{
    let session = Arc::new(tokio::sync::Mutex::new(None::<Arc<Session>>));
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();

    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = handle_message(
            trimmed,
            || async {
                let mut guard = session.lock().await;
                if guard.as_ref().is_some_and(|s| s.cdp.is_closed()) {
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
            version,
        )
        .await;
        if let Some(reply) = reply {
            if stdout
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .is_err()
            {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum McpAgent {
    #[value(name = "claude-code")]
    ClaudeCode,
    Codex,
    Cursor,
    Vscode,
}

impl McpAgent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Vscode => "vscode",
        }
    }
}

fn entry(agent: McpAgent, stdio: bool) -> Map<String, Value> {
    let mut map = Map::new();
    if stdio {
        map.insert("type".into(), json!("stdio"));
    }
    map.insert("command".into(), json!("bay"));
    map.insert(
        "args".into(),
        json!(["mcp", "serve", "--agent", agent.as_str()]),
    );
    map
}

pub fn mcp_config_path(agent: McpAgent, home: &Path) -> PathBuf {
    match agent {
        McpAgent::ClaudeCode => home.join(".claude.json"),
        McpAgent::Codex => home.join(".codex/config.toml"),
        McpAgent::Cursor => home.join(".cursor/mcp.json"),
        McpAgent::Vscode => {
            #[cfg(target_os = "macos")]
            {
                home.join("Library/Application Support/Code/User/mcp.json")
            }
            #[cfg(windows)]
            {
                std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join("AppData/Roaming"))
                    .join("Code/User/mcp.json")
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                home.join(".config/Code/User/mcp.json")
            }
        }
    }
}

pub fn with_json_entry(
    existing: &str,
    key: &str,
    entry_value: Map<String, Value>,
) -> Result<String, String> {
    let parsed: Value = if existing.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(existing).map_err(|e| e.to_string())?
    };
    let mut config = parsed
        .as_object()
        .cloned()
        .ok_or("The MCP config must be a JSON object")?;
    let mut servers = match config.get(key) {
        None => Map::new(),
        Some(Value::Object(servers)) => servers.clone(),
        Some(_) => return Err(format!("{key} must be a JSON object")),
    };
    servers.insert("bay".into(), Value::Object(entry_value));
    config.insert(key.into(), Value::Object(servers));
    let formatted =
        serde_json::to_string_pretty(&Value::Object(config)).map_err(|e| e.to_string())?;
    Ok(format!("{formatted}\n"))
}

pub fn with_toml_entry(existing: &str, agent: McpAgent) -> Result<String, String> {
    use toml_edit::{Array, DocumentMut, Item, Table, value};
    let mut config = existing.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    let servers = config
        .entry("mcp_servers")
        .or_insert_with(|| {
            let mut t = Table::new();
            t.set_implicit(true);
            Item::Table(t)
        })
        .as_table_like_mut()
        .ok_or("mcp_servers must be a TOML table")?;
    let mut bay = Table::new();
    bay.insert("command", value("bay"));
    let args: Array = ["mcp", "serve", "--agent", agent.as_str()]
        .into_iter()
        .collect();
    bay.insert("args", value(args));
    servers.insert("bay", Item::Table(bay));
    let updated = config.to_string();
    updated.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    Ok(updated)
}

pub fn install_mcp(agent: McpAgent, home: Option<&Path>) -> Result<PathBuf, String> {
    let home_owned = home_dir();
    let path = mcp_config_path(agent, home.unwrap_or(&home_owned));
    let existing = if path.exists() {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())?
    } else {
        String::new()
    };
    let next = match agent {
        McpAgent::Codex => with_toml_entry(&existing, agent)?,
        McpAgent::Vscode => with_json_entry(&existing, "servers", entry(agent, true))?,
        McpAgent::ClaudeCode => with_json_entry(&existing, "mcpServers", entry(agent, true))?,
        McpAgent::Cursor => with_json_entry(&existing, "mcpServers", entry(agent, false))?,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, next).map_err(|e| e.to_string())?;
    Ok(path)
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
                id: id.into(),
                title: title.into(),
                url: url.into(),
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
        fn evaluate(&self, _: String) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async { Ok(json!("Hello from the page")) })
        }
        fn goto(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("goto {url}"));
                Ok(())
            })
        }
        fn click(&self, sel: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("click {sel}"));
                Ok(())
            })
        }
        fn type_text(&self, sel: String, text: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("type {sel} {text}"));
                Ok(())
            })
        }
        fn press_key(&self, key: String) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                self.log.lock().unwrap().push(format!("key {key}"));
                Ok(())
            })
        }
        fn send(&self, _: String, _: Value, _: u64) -> BoxFuture<'_, Result<Value, String>> {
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
            _: Option<Option<String>>,
        ) -> BoxFuture<'_, Result<Vec<Arc<dyn McpTab>>, String>> {
            Box::pin(async move {
                Ok(vec![
                    self.a.clone() as Arc<dyn McpTab>,
                    self.b.clone() as Arc<dyn McpTab>,
                ])
            })
        }
        fn new_tab(&self, url: String, _: bool) -> BoxFuture<'_, Result<Arc<dyn McpTab>, String>> {
            Box::pin(async move { Ok(FakeTab::new("C", "New", &url) as Arc<dyn McpTab>) })
        }
        fn current_tab(
            &self,
            tabs: Vec<Arc<dyn McpTab>>,
            active: Option<Option<String>>,
        ) -> BoxFuture<'_, Option<Arc<dyn McpTab>>> {
            Box::pin(async move {
                let t = active??;
                tabs.into_iter().find(|tab| tab.target_id() == t)
            })
        }
        fn active_target(&self) -> BoxFuture<'_, Option<Option<String>>> {
            Box::pin(async { Some(Some("B".into())) })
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
                "jsonrpc": "2.0", "id": 1,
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
                "1"
            )
            .await
            .is_none()
        );
        assert_eq!(
            handle_message("{not json", connect, "1").await.unwrap()["error"]["code"],
            -32700
        );
        assert_eq!(
            handle_message(
                &json!({"jsonrpc": "2.0", "id": 2, "method": "nope"}).to_string(),
                connect,
                "1"
            )
            .await
            .unwrap()["error"]["code"],
            -32601
        );
        let tool_err = handle_message(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "click", "arguments": {}}}).to_string(), connect, "1").await.unwrap();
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
        assert_eq!(
            serde_json::from_str::<Value>(listed[0]["text"].as_str().unwrap()).unwrap(),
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
            vec!["type #q bay", "key Enter"]
        );
        assert_eq!(*browser.a.log.lock().unwrap(), vec!["click button"]);
        assert!(
            call_tool(
                browser.as_ref(),
                "click",
                json!({"selector": "x", "tab": "Z"}).as_object().unwrap()
            )
            .await
            .unwrap_err()
            .contains("no tab Z")
        );
        assert_eq!(
            call_tool(browser.as_ref(), "read_page", &empty)
                .await
                .unwrap(),
            vec![
                json!({"type": "text", "text": "# Second\nhttps://b.example/\n\nHello from the page"})
            ]
        );
        assert_eq!(
            call_tool(browser.as_ref(), "screenshot", &empty)
                .await
                .unwrap(),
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
        let before = json!({"theme": "dark", "mcpServers": { "other": { "command": "x" }, "bay": { "command": "old" } }}).to_string();
        let mut e = Map::new();
        e.insert("command".into(), json!("bay"));
        e.insert("args".into(), json!(["mcp", "serve"]));
        let updated: Value =
            serde_json::from_str(&with_json_entry(&before, "mcpServers", e).unwrap()).unwrap();
        assert_eq!(
            updated,
            json!({"theme": "dark", "mcpServers": { "other": { "command": "x" }, "bay": { "command": "bay", "args": ["mcp", "serve"] } }})
        );

        let toml_before = "model = \"o3\"\n\n[mcp_servers.bay]\ncommand = \"old\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
        let edited = with_toml_entry(toml_before, McpAgent::Codex)
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap();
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
    }
}
