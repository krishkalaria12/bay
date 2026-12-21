//! A connected browser session and its web page tabs over Chrome DevTools Protocol.
//!
//! Mirrors the Rust-side subset of apps/cli/src/browser.ts needed by `bay mcp` and `bay on` (`bay exec` uses
//! `prelude.js` inside QuickJS).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, OnceCell};

use crate::cdp::{Cdp, CdpFailure};
use crate::endpoint::{Endpoint, EndpointError, NOT_REACHABLE};
use crate::util::clip;

const PAGE_SCHEMES: &[&str] = &["http:", "https:", "about:", "data:", "blob:"];
const CONNECT_TIMEOUT_MS: u64 = 10_000;
const PROBE_TIMEOUT_MS: u64 = 2_000;
const NAVIGATION_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo {
    pub target_id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub attached: Option<bool>,
}

/// A page the bay command can reach: http(s) and the throwaway schemes, never Bay's own views or `file://`.
pub fn is_page(target: &TargetInfo) -> bool {
    target.target_type == "page" && PAGE_SCHEMES.iter().any(|s| target.url.starts_with(s))
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct BrowserError(pub String);

impl From<CdpFailure> for BrowserError {
    fn from(error: CdpFailure) -> Self {
        Self(error.message())
    }
}

pub struct Session {
    pub cdp: Cdp,
    endpoint: Endpoint,
    tabs: Mutex<HashMap<String, Arc<Tab>>>,
}

impl Session {
    pub fn new(endpoint: Endpoint) -> Arc<Self> {
        let cdp = Cdp::new();
        cdp.disable_event_queue();
        Arc::new(Self {
            cdp,
            endpoint,
            tabs: Mutex::new(HashMap::new()),
        })
    }

    pub async fn connect(&self) -> Result<(), EndpointError> {
        let result = async {
            self.cdp.open(&self.endpoint.ws, CONNECT_TIMEOUT_MS).await?;
            self.cdp
                .call("Target.getTargets", &json!({}), None, CONNECT_TIMEOUT_MS)
                .await
                .map_err(|e| e.message())?;
            Ok::<_, String>(())
        }
        .await;
        if let Err(error) = result {
            self.cdp.close().await;
            return Err(EndpointError::new(self.unreachable(&error)));
        }
        Ok(())
    }

    pub fn unreachable(&self, error: &str) -> String {
        if !self.endpoint.explicit {
            return NOT_REACHABLE.to_owned();
        }
        format!("can't connect to {} ({error})", self.endpoint.source)
    }

    pub fn lost(&self) -> &str {
        &self.endpoint.source
    }

    pub async fn get_targets(&self) -> Result<Vec<TargetInfo>, BrowserError> {
        let reply = self
            .cdp
            .call("Target.getTargets", &json!({}), None, 15_000)
            .await?;
        let Some(list) = reply["targetInfos"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(list
            .iter()
            .filter_map(|item| serde_json::from_value::<TargetInfo>(item.clone()).ok())
            .collect())
    }

    pub fn tab_for(self: &Arc<Self>, target_id: &str) -> Arc<Tab> {
        self.tabs
            .lock()
            .expect("the tab map is never poisoned")
            .entry(target_id.to_owned())
            .or_insert_with(|| {
                Arc::new(Tab {
                    session: Arc::clone(self),
                    target_id: target_id.to_owned(),
                    session_id: AsyncMutex::new(None),
                    input_ready: OnceCell::new(),
                })
            })
            .clone()
    }

    /// Every web page tab, the user's included, with blank ones only when one is the tab they're looking at.
    pub async fn page_tabs(
        self: &Arc<Self>,
        active: Option<Option<&str>>,
    ) -> Result<Vec<Arc<Tab>>, BrowserError> {
        Ok(self
            .get_targets()
            .await?
            .into_iter()
            .filter(is_page)
            .filter(|t| {
                t.url != "about:blank"
                    || active.is_none()
                    || active == Some(Some(t.target_id.as_str()))
            })
            .map(|t| self.tab_for(&t.target_id))
            .collect())
    }

    pub async fn new_tab(
        self: &Arc<Self>,
        url: &str,
        background: bool,
    ) -> Result<Arc<Tab>, BrowserError> {
        let reply = self
            .cdp
            .call(
                "Target.createTarget",
                &json!({"url": "about:blank", "background": background}),
                None,
                15_000,
            )
            .await?;
        let target_id = reply["targetId"]
            .as_str()
            .ok_or_else(|| BrowserError("Target.createTarget returned no targetId".to_owned()))?;
        let tab = self.tab_for(target_id);
        if !url.is_empty() && url != "about:blank" {
            tab.goto(url).await?;
        }
        Ok(tab)
    }

    /// The tab the user is looking at, when Bay says which one it is; otherwise the one that is visible and focused.
    pub async fn current_tab(
        &self,
        tabs: &[Arc<Tab>],
        active: Option<Option<&str>>,
    ) -> Option<Arc<Tab>> {
        if let Some(target) = active {
            let target = target?;
            return tabs.iter().find(|tab| tab.target_id == target).cloned();
        }
        let probes = futures_util::future::join_all(tabs.iter().map(|tab| {
            let tab = Arc::clone(tab);
            async move {
                let (visible, focused) = tab.probe().await;
                (tab, visible, focused)
            }
        }))
        .await;
        probes
            .iter()
            .find(|(_, v, f)| *v && *f)
            .or_else(|| probes.iter().find(|(_, v, _)| *v))
            .map(|(tab, _, _)| Arc::clone(tab))
    }

    /// Which page is in front, from Bay's own control endpoint; `None` when Bay doesn't say.
    pub async fn active_target(&self) -> Option<Option<String>> {
        let url = self.endpoint.active.as_deref()?;
        let body = tokio::time::timeout(Duration::from_secs(3), crate::http::get_json(url))
            .await
            .ok()?
            .ok()?;
        match body.as_object()?.get("targetId")? {
            Value::Null => Some(None),
            Value::String(id) => Some(Some(id.clone())),
            _ => None,
        }
    }

    pub async fn close(&self) {
        self.cdp.close().await;
    }
}

pub struct Tab {
    session: Arc<Session>,
    pub target_id: String,
    session_id: AsyncMutex<Option<String>>,
    input_ready: OnceCell<()>,
}

impl Tab {
    pub async fn attach(&self) -> Result<String, BrowserError> {
        let mut guard = self.session_id.lock().await;
        if let Some(id) = guard.as_ref() {
            return Ok(id.clone());
        }
        let reply = self
            .session
            .cdp
            .call(
                "Target.attachToTarget",
                &json!({"targetId": self.target_id, "flatten": true}),
                None,
                15_000,
            )
            .await?;
        let id = reply["sessionId"]
            .as_str()
            .ok_or_else(|| BrowserError("Target.attachToTarget returned no sessionId".to_owned()))?
            .to_owned();
        *guard = Some(id.clone());
        Ok(id)
    }

    pub async fn send(
        &self,
        method: &str,
        params: &Value,
        timeout_ms: u64,
    ) -> Result<Value, BrowserError> {
        let session = self.attach().await?;
        if method.starts_with("Input.") {
            self.prepare_input(&session).await;
        }
        self.session
            .cdp
            .call(method, params, Some(&session), timeout_ms)
            .await
            .map_err(Into::into)
    }

    /// Focus emulation renders background tabs as shown while this connection lasts so input isn't dropped.
    async fn prepare_input(&self, session: &str) {
        self.input_ready
            .get_or_init(|| async {
                let cdp = &self.session.cdp;
                if cdp
                    .call(
                        "Emulation.setFocusEmulationEnabled",
                        &json!({"enabled": true}),
                        Some(session),
                        15_000,
                    )
                    .await
                    .is_err()
                {
                    return;
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    match cdp
                        .call(
                            "Runtime.evaluate",
                            &json!({"expression": "document.visibilityState", "returnByValue": true}),
                            Some(session),
                            15_000,
                        )
                        .await
                    {
                        Ok(reply) if reply.pointer("/result/value").and_then(Value::as_str) == Some("visible") => return,
                        Err(_) => return,
                        Ok(_) => tokio::time::sleep(Duration::from_millis(25)).await,
                    }
                }
            })
            .await;
    }

    pub async fn info(&self) -> Option<TargetInfo> {
        let reply = self
            .session
            .cdp
            .call(
                "Target.getTargetInfo",
                &json!({"targetId": self.target_id}),
                None,
                15_000,
            )
            .await
            .ok()?;
        serde_json::from_value(reply.get("targetInfo")?.clone()).ok()
    }

    pub async fn url(&self) -> Result<String, BrowserError> {
        if let Some(info) = self.info().await
            && !info.url.is_empty()
        {
            return Ok(info.url);
        }
        self.evaluate_string("location.href").await
    }

    pub async fn title(&self) -> Result<String, BrowserError> {
        self.evaluate_string("document.title").await
    }

    async fn evaluate_string(&self, expression: &str) -> Result<String, BrowserError> {
        Ok(match self.evaluate(expression, 15_000).await? {
            Value::String(text) => text,
            other => other.to_string(),
        })
    }

    pub async fn evaluate(&self, expression: &str, timeout_ms: u64) -> Result<Value, BrowserError> {
        let reply = self
            .send(
                "Runtime.evaluate",
                &json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": false,
                }),
                timeout_ms,
            )
            .await?;

        if let Some(details) = reply.get("exceptionDetails").filter(|v| v.is_object()) {
            let exc = details.get("exception").filter(|v| v.is_object());
            let message = exc
                .and_then(|e| e["description"].as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    exc.and_then(|e| e["value"].as_str())
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| details["text"].as_str())
                .unwrap_or("the script threw");
            return Err(BrowserError(format!(
                "JavaScript error: {}",
                clip(message, 2000)
            )));
        }

        Ok(reply
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }

    async fn probe(&self) -> (bool, bool) {
        let Ok(Value::Array(items)) = self
            .evaluate(
                "[document.visibilityState === 'visible', document.hasFocus()]",
                PROBE_TIMEOUT_MS,
            )
            .await
        else {
            return (false, false);
        };
        (
            items.first().and_then(Value::as_bool).unwrap_or(false),
            items.get(1).and_then(Value::as_bool).unwrap_or(false),
        )
    }

    pub async fn goto(&self, url: &str) -> Result<(), BrowserError> {
        let (_guard, mut events) = self.session.cdp.subscribe();
        self.send("Page.enable", &json!({}), 15_000).await?;
        self.send(
            "Page.setLifecycleEventsEnabled",
            &json!({"enabled": true}),
            15_000,
        )
        .await?;
        let session_id = self.attach().await?;
        let reply = self
            .send(
                "Page.navigate",
                &json!({"url": url}),
                NAVIGATION_TIMEOUT_MS.max(15_000),
            )
            .await?;

        if let Some(error_text) = reply["errorText"].as_str().filter(|s| !s.is_empty()) {
            return Err(BrowserError(format!("couldn't open {url}: {error_text}")));
        }

        // Same-document navigations have no loader. A new document must finish its own loader, not a load event
        // or readyState left over from the page that was showing before Page.navigate answered.
        let Some(loader) = reply["loaderId"].as_str().filter(|id| !id.is_empty()) else {
            return Ok(());
        };
        let frame = reply["frameId"]
            .as_str()
            .ok_or_else(|| BrowserError("Page.navigate returned no frameId".to_owned()))?;
        let timeout = tokio::time::sleep(Duration::from_millis(NAVIGATION_TIMEOUT_MS));
        tokio::pin!(timeout);
        loop {
            tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else { return Err(CdpFailure::Lost.into()) };
                    let params = &event["params"];
                    if event["sessionId"].as_str() == Some(session_id.as_str())
                        && event["method"] == "Page.lifecycleEvent"
                        && params["name"] == "load"
                        && params["frameId"].as_str() == Some(frame)
                        && params["loaderId"].as_str() == Some(loader)
                    {
                        return Ok(());
                    }
                }
                () = self.session.cdp.closed() => return Err(CdpFailure::Lost.into()),
                () = &mut timeout => break,
            }
        }

        Err(BrowserError(format!(
            "{url} didn't finish loading in {}s",
            NAVIGATION_TIMEOUT_MS / 1000
        )))
    }

    pub async fn click(&self, selector: &str) -> Result<(), BrowserError> {
        let expression = format!(
            "(() => {{ const el = ({})[0]; if (!el) return null; el.scrollIntoView({{ block: 'center', inline: 'center', behavior: 'instant' }}); const r = el.getBoundingClientRect(); return {{ x: r.x + r.width / 2, y: r.y + r.height / 2 }}; }})()",
            matcher(selector)
        );
        let box_val = self.evaluate(&expression, 15_000).await?;
        let Some(obj) = box_val.as_object() else {
            return Err(BrowserError(format!("no element matched {selector}")));
        };
        let x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0).round() as i64;
        let y = obj.get("y").and_then(Value::as_f64).unwrap_or(0.0).round() as i64;

        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let buttons = i32::from(kind == "mousePressed");
            self.send(
                "Input.dispatchMouseEvent",
                &json!({"type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1}),
                15_000,
            )
            .await?;
        }
        Ok(())
    }

    pub async fn type_text(&self, selector: &str, text: &str) -> Result<(), BrowserError> {
        let exists = self
            .evaluate(
                &format!(
                    "(() => {{ const el = ({})[0]; if (!el) return false; el.focus(); return true; }})()",
                    matcher(selector)
                ),
                15_000,
            )
            .await?
            .as_bool()
            .unwrap_or(false);
        if !exists {
            return Err(BrowserError(format!("no element matched {selector}")));
        }

        let (body, submit) = split_enter(text);
        if !body.is_empty() {
            self.send("Input.insertText", &json!({"text": body}), 15_000)
                .await?;
        }
        if submit {
            self.press_key("Enter").await?;
        }
        Ok(())
    }

    pub async fn press_key(&self, key: &str) -> Result<(), BrowserError> {
        if let Some((code, key_code, text)) = named_key(key) {
            let send = |kind: &str, ch: Option<&str>| {
                let mut ev = json!({
                    "type": kind,
                    "key": code,
                    "code": code,
                    "windowsVirtualKeyCode": key_code,
                    "nativeVirtualKeyCode": key_code,
                });
                if let Some(ch) = ch {
                    ev["text"] = json!(ch);
                }
                ev
            };
            self.send("Input.dispatchKeyEvent", &send("rawKeyDown", None), 15_000)
                .await?;
            if let Some(text) = text {
                self.send("Input.dispatchKeyEvent", &send("char", Some(text)), 15_000)
                    .await?;
            }
            self.send("Input.dispatchKeyEvent", &send("keyUp", None), 15_000)
                .await?;
            return Ok(());
        }

        if key.chars().count() != 1 {
            return Err(BrowserError(format!("unknown key: {key}")));
        }
        self.send(
            "Input.dispatchKeyEvent",
            &json!({"type": "keyDown", "text": key, "key": key, "unmodifiedText": key}),
            15_000,
        )
        .await?;
        self.send(
            "Input.dispatchKeyEvent",
            &json!({"type": "keyUp", "key": key, "unmodifiedText": key}),
            15_000,
        )
        .await?;
        Ok(())
    }
}

fn matcher(selector: &str) -> String {
    let text = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_owned());
    if selector.starts_with(['/', '(']) {
        format!(
            "(() => {{ const found = document.evaluate({text}, document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null); return Array.from({{ length: found.snapshotLength }}, (_, i) => found.snapshotItem(i)); }})()"
        )
    } else {
        format!("document.querySelectorAll({text})")
    }
}

fn split_enter(text: &str) -> (&str, bool) {
    text.strip_suffix(['\r', '\n'])
        .map_or((text, false), |s| (s, true))
}

fn named_key(key: &str) -> Option<(&'static str, u16, Option<&'static str>)> {
    match key.to_ascii_lowercase().as_str() {
        "enter" => Some(("Enter", 13, Some("\r"))),
        "tab" => Some(("Tab", 9, None)),
        "escape" => Some(("Escape", 27, None)),
        "backspace" => Some(("Backspace", 8, None)),
        "delete" => Some(("Delete", 46, None)),
        "arrowleft" => Some(("ArrowLeft", 37, None)),
        "arrowup" => Some(("ArrowUp", 38, None)),
        "arrowright" => Some(("ArrowRight", 39, None)),
        "arrowdown" => Some(("ArrowDown", 40, None)),
        "home" => Some(("Home", 36, None)),
        "end" => Some(("End", 35, None)),
        "pageup" => Some(("PageUp", 33, None)),
        "pagedown" => Some(("PageDown", 34, None)),
        "space" => Some(("Space", 32, Some(" "))),
        _ => None,
    }
}
