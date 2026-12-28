//! Warm persistent CDP connection manager for the `bay browse` daemon.
//!
//! Resolves live DevTools endpoints via `BayControl.sock` (`control.devtoolsEndpoint`) first to
//! avoid stale `BayControl.json` races, maintains one persistent WebSocket + flat tab sessions +
//! `bay-browse` isolated worlds, handles smart 30s idle disconnect & seamless reconnect, and
//! enforces terminal-loss safety (`outcome_unknown` on browser disconnect during writes).

use std::time::Duration;

use serde_json::{Value, json};

use crate::caller::CallerPayload;
use crate::cdp::{Cdp, CdpFailure};
use crate::control_client::ControlClient;
use crate::endpoint::{EndpointChoice, resolve_endpoint};
use crate::http::get_json;

use super::DaemonConfig;
use super::keys::modifiers_of;
use super::state::{AttachedTab, ISOLATED_WORLD_NAME, SessionState, TabOptions, now_ms};

/// Blocked URL patterns applied to session tabs when `--lean` mode is enabled.
const LEAN_BLOCKED_URLS: &[&str] = &[
    "*.png",
    "*.jpg",
    "*.jpeg",
    "*.gif",
    "*.webp",
    "*.avif",
    "*.svg",
    "*.ico",
    "*.woff",
    "*.woff2",
    "*.ttf",
    "*.otf",
    "*.mp4",
    "*.webm",
    "*.mp3",
    "*.wav",
    "*google-analytics.com*",
    "*googletagmanager.com*",
    "*doubleclick.net*",
];

/// Chromium's answer when an isolated world went away with the page it was made in.
const MISSING_CONTEXT: &str = "Cannot find context with specified id";

/// Bay's answer when the tab behind a session was closed.
const MISSING_SESSION: &str = "no attached session has that sessionId";

/// CSS injected into session tabs when `--instant-motion` is enabled.
const INSTANT_MOTION_SCRIPT: &str = r#"(() => {
  if (document.getElementById('__bay_instant_motion')) return;
  const s = document.createElement('style');
  s.id = '__bay_instant_motion';
  s.textContent = '*, *::before, *::after { animation-duration: 0.001ms !important; animation-iteration-count: 1 !important; transition-duration: 0.001ms !important; scroll-behavior: auto !important; }';
  const attach = () => (document.head || document.documentElement).appendChild(s);
  if (document.documentElement) attach();
  else {
    const observer = new MutationObserver(() => {
      if (!document.documentElement) return;
      observer.disconnect();
      attach();
    });
    observer.observe(document, {childList: true});
  }
})();"#;

#[derive(Clone, Debug)]
pub struct BrowseError {
    pub code: &'static str,
    pub message: String,
}

impl BrowseError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new("bad_request", message)
    }

    pub fn unreachable(message: impl Into<String>) -> Self {
        Self::new("unreachable", message)
    }

    pub fn outcome_unknown(message: impl Into<String>) -> Self {
        Self::new("outcome_unknown", message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", message)
    }
}

/// The value in a `Runtime.evaluate` reply, or what the expression threw.
pub fn evaluated_value(reply: &Value) -> Result<Value, BrowseError> {
    if let Some(exception) = reply.get("exceptionDetails") {
        let text = exception
            .pointer("/exception/description")
            .or_else(|| exception.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("JavaScript exception");
        return Err(BrowseError::failed(text));
    }
    Ok(reply
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null))
}

/// Live CDP link owned by one `bay browse` daemon.
pub struct WarmCdp {
    config: DaemonConfig,
    world_name: String,
    cdp: Option<Cdp>,
    active_endpoint_url: Option<String>,
    intentional_idle_drop: bool,
    /// The program whose command runs now. The daemon outlives the one that started it.
    caller: CallerPayload,
}

impl WarmCdp {
    pub fn new(config: DaemonConfig) -> Result<Self, String> {
        // Concurrent daemons can attach to the same frame. Chromium can reuse named
        // worlds, so each instance needs its own registry of exact DOM references.
        let nonce = getrandom::u64().map_err(|e| format!("rng failed: {e}"))?;
        Ok(Self {
            config,
            world_name: format!("{ISOLATED_WORLD_NAME}-{nonce:016x}"),
            cdp: None,
            active_endpoint_url: None,
            intentional_idle_drop: false,
            caller: CallerPayload::default(),
        })
    }

    /// Notes which program's command runs next, and tells Bay when it's another than before.
    pub fn set_caller(&mut self, caller: CallerPayload) {
        if caller == self.caller {
            return;
        }
        if let Some(cdp) = &self.cdp {
            cdp.introduce(&caller);
        }
        self.caller = caller;
    }

    /// True if a live, open CDP WebSocket is currently held.
    pub fn is_connected(&self) -> bool {
        self.cdp.as_ref().is_some_and(|c| !c.is_closed())
    }

    /// Voluntarily drops the CDP WebSocket after 30s idle so Bay's Control Pill hides while the
    /// daemon keeps session state warm in RAM.
    pub async fn disconnect_for_idle(&mut self, state: &mut SessionState) {
        self.intentional_idle_drop = true;
        if let Some(cdp) = self.cdp.take() {
            cdp.close().await;
        }
        state.clear_cdp_links();
    }

    /// Shuts down the CDP WebSocket completely.
    pub async fn close(&mut self, state: &mut SessionState) {
        self.intentional_idle_drop = true;
        if let Some(cdp) = self.cdp.take() {
            cdp.close().await;
        }
        state.clear_cdp_links();
    }

    /// Ensures a live CDP WebSocket is open. Reconnects seamlessly after an intentional idle drop;
    /// if the previous connection ended unexpectedly (Stop button / browser quit), marks terminal
    /// loss until the next read or explicit reconnect.
    pub async fn ensure_connected(
        &mut self,
        state: &mut SessionState,
        mutating: bool,
    ) -> Result<Cdp, BrowseError> {
        if let Some(cdp) = &self.cdp {
            if !cdp.is_closed() {
                return Ok(cdp.clone());
            }
            // Connection dropped while we were holding it!
            self.cdp = None;
            state.clear_cdp_links();
            if !self.intentional_idle_drop {
                state.terminal_disconnect = true;
                if mutating {
                    return Err(BrowseError::outcome_unknown(
                        "Bay closed the control connection; refusing to auto-retry a mutating command.",
                    ));
                }
            }
        }

        let (ws_url, active_url, generation) = self.resolve_live_endpoint().await?;
        if let (Some(prev), Some(next)) = (state.browser_generation, generation)
            && prev != next
        {
            // Browser restarted — clear stale target pointers.
            state.attached.clear();
            state.tab_options.clear();
            state.current_target_id = None;
        }
        state.browser_generation = generation;

        let cdp = Cdp::new();
        cdp.disable_event_queue();
        cdp.open_for(&self.caller, &ws_url, 10_000)
            .await
            .map_err(|err| {
                BrowseError::unreachable(format!("couldn't connect to Bay DevTools: {err}"))
            })?;

        self.intentional_idle_drop = false;
        self.active_endpoint_url = active_url;
        self.cdp = Some(cdp.clone());
        state.cdp_connected = true;
        state.terminal_disconnect = false;
        if state.commands_served > 0 {
            state.reconnects += 1;
        }
        Ok(cdp)
    }

    /// Resolves `(ws_url, active_http_url, browser_generation)`, preferring Bay's native control
    /// socket (`control.devtoolsEndpoint`) when no explicit `--ws`/`--port` override was supplied.
    async fn resolve_live_endpoint(
        &self,
    ) -> Result<(String, Option<String>, Option<u64>), BrowseError> {
        if self.config.ws.is_none()
            && self.config.port.is_none()
            && let Ok(mut control) =
                ControlClient::connect(self.config.data_dir.as_deref(), Duration::from_secs(2))
                    .await
            && let Ok(ep) = control
                .call(
                    "control.devtoolsEndpoint",
                    json!({}),
                    Duration::from_secs(2),
                )
                .await
            && ep.get("state").and_then(Value::as_str) == Some("on")
            && let Some(ws) = ep.get("ws").and_then(Value::as_str)
        {
            let active = ep.get("active").and_then(Value::as_str).map(str::to_owned);
            let gen_id = ep.get("generation").and_then(Value::as_u64);
            return Ok((ws.to_owned(), active, gen_id));
        }
        let choice = EndpointChoice {
            ws: self.config.ws.clone(),
            port: self.config.port,
            data_dir: self.config.data_dir.clone(),
        };
        let ep = resolve_endpoint(&choice)
            .await
            .map_err(|err| BrowseError::unreachable(err.to_string()))?;
        Ok((ep.ws, ep.active, None))
    }

    /// Calls a CDP method and translates connection loss during a mutating command into explicit
    /// `outcome_unknown` (never retrying). An evaluation whose page was left is sent once more, into the page the tab
    /// shows now: Chromium refused it before running any of it.
    pub async fn cdp_call(
        &mut self,
        state: &mut SessionState,
        method: &str,
        params: &Value,
        session_id: Option<&str>,
        mutating: bool,
        timeout_ms: u64,
    ) -> Result<Value, BrowseError> {
        let answer = self
            .call_once(state, method, params, session_id, mutating, timeout_ms)
            .await;
        let Some(session_id) = session_id else {
            return answer;
        };
        let Some(left_world) = params.get("contextId").and_then(Value::as_i64) else {
            return answer;
        };
        if !matches!(&answer, Err(error) if error.message.contains(MISSING_CONTEXT)) {
            return answer;
        }
        let Some(world_id) = self
            .world_after_navigation(state, session_id, left_world)
            .await
        else {
            return answer;
        };
        let mut params = params.clone();
        params["contextId"] = json!(world_id);
        self.call_once(
            state,
            method,
            &params,
            Some(session_id),
            mutating,
            timeout_ms,
        )
        .await
    }

    /// The world of the page now in `session_id`'s tab, given that `left_world` is gone.
    async fn world_after_navigation(
        &mut self,
        state: &mut SessionState,
        session_id: &str,
        left_world: i64,
    ) -> Option<i64> {
        let tab = state.tab_of_session(session_id)?;
        if tab.world_id == Some(left_world) {
            tab.leave_page();
        }
        if let Some(world_id) = tab.world_id {
            return Some(world_id);
        }
        self.create_isolated_world(state, session_id).await.ok()
    }

    async fn call_once(
        &mut self,
        state: &mut SessionState,
        method: &str,
        params: &Value,
        session_id: Option<&str>,
        mutating: bool,
        timeout_ms: u64,
    ) -> Result<Value, BrowseError> {
        let cdp = self.ensure_connected(state, mutating).await?;
        match cdp.call(method, params, session_id, timeout_ms).await {
            Ok(val) => {
                if method == "Runtime.evaluate" && val.get("exceptionDetails").is_some() {
                    evaluated_value(&val)?;
                }
                Ok(val)
            }
            Err(CdpFailure::Lost) => {
                self.cdp = None;
                state.clear_cdp_links();
                state.terminal_disconnect = true;
                if mutating {
                    Err(BrowseError::outcome_unknown(format!(
                        "Connection to Bay dropped while executing `{method}`; outcome is unknown (not retried)."
                    )))
                } else {
                    Err(BrowseError::unreachable(
                        "Connection to Bay closed during command.",
                    ))
                }
            }
            Err(CdpFailure::Cdp(msg)) => {
                if let Some(session_id) = session_id.filter(|_| msg.contains(MISSING_SESSION)) {
                    state.forget_session(session_id);
                    return Err(BrowseError::new(
                        "tab_closed",
                        "The tab was closed. Take the tab in front with `bay browse here`, or open one with `bay browse open <url>`.",
                    ));
                }
                Err(BrowseError::failed(msg))
            }
        }
    }

    /// Lists all web page targets from Chromium's `Target.getTargets`.
    pub async fn list_page_targets(
        &mut self,
        state: &mut SessionState,
    ) -> Result<Vec<Value>, BrowseError> {
        let reply = self
            .cdp_call(state, "Target.getTargets", &json!({}), None, false, 10_000)
            .await?;
        let targets: Vec<Value> = reply
            .get("targetInfos")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            .cloned()
            .collect();
        Ok(targets)
    }

    /// Resolves the target ID to operate on: explicit `tab_arg`, else current session target,
    /// else Bay's active tab (`/bay/active`), else first available web page target.
    pub async fn resolve_target(
        &mut self,
        state: &mut SessionState,
        explicit: Option<&str>,
    ) -> Result<String, BrowseError> {
        if let Some(id) = explicit.filter(|s| !s.is_empty()) {
            return Ok(id.to_owned());
        }
        if let Some(current) = state.current_target_id.clone() {
            // Verify target is still attached or exists.
            if state.attached.contains_key(&current) {
                return Ok(current);
            }
            let targets = self.list_page_targets(state).await?;
            if targets
                .iter()
                .any(|t| t.get("targetId").and_then(Value::as_str) == Some(current.as_str()))
            {
                return Ok(current);
            }
            state.current_target_id = None;
        }
        // Bay gives the endpoint's address on connecting.
        self.ensure_connected(state, false).await?;
        if let Some(active_url) = self.active_endpoint_url.clone()
            && let Ok(Ok(body)) =
                tokio::time::timeout(Duration::from_secs(2), get_json(&active_url)).await
            && let Some(tid) = body
                .get("targetId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            state.current_target_id = Some(tid.to_owned());
            return Ok(tid.to_owned());
        }
        let targets = self.list_page_targets(state).await?;
        let first = targets
            .iter()
            .find_map(|t| t.get("targetId").and_then(Value::as_str))
            .ok_or_else(|| {
                BrowseError::failed(
                    "No open web page tab found. Open one with `bay browse open <url>`.",
                )
            })?;
        state.current_target_id = Some(first.to_owned());
        Ok(first.to_owned())
    }

    /// Ensures a flat CDP session is attached for `target_id` and returns its `sessionId`.
    /// On warm calls, this is a zero-IPC HashMap lookup!
    pub async fn ensure_attached(
        &mut self,
        state: &mut SessionState,
        target_id: &str,
        mutating: bool,
    ) -> Result<String, BrowseError> {
        let _ = self.ensure_connected(state, mutating).await?;
        if let Some(tab) = state.attached.get_mut(target_id) {
            tab.last_used_ms = now_ms();
            return Ok(tab.session_id.clone());
        }

        let reply = self
            .cdp_call(
                state,
                "Target.attachToTarget",
                &json!({ "targetId": target_id, "flatten": true }),
                None,
                mutating,
                10_000,
            )
            .await?;
        let session_id = reply
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| BrowseError::failed("Target.attachToTarget returned no sessionId"))?
            .to_owned();

        // Enable focus emulation once upon attach (no visibility polling loop!).
        let _ = self
            .cdp_call(
                state,
                "Emulation.setFocusEmulationEnabled",
                &json!({ "enabled": true }),
                Some(&session_id),
                false,
                5_000,
            )
            .await;

        if let Some(options) = state.tab_options.get(target_id).copied() {
            self.apply_tab_options(state, &session_id, options).await?;
        }
        let owned = state.owned_targets.contains(target_id);
        state.attached.insert(
            target_id.to_owned(),
            AttachedTab {
                target_id: target_id.to_owned(),
                session_id: session_id.clone(),
                world_id: None,
                bay_tab_id: None,
                owned_by_session: owned,
                refs: Default::default(),
                earlier_refs: Default::default(),
                last_snapshot_lines: Vec::new(),
                last_used_ms: now_ms(),
            },
        );
        Ok(session_id)
    }

    /// Ensures a `bay-browse` isolated world exists on `target_id` (or returns cached context ID).
    pub async fn ensure_isolated_world(
        &mut self,
        state: &mut SessionState,
        target_id: &str,
    ) -> Result<(String, i64), BrowseError> {
        let session_id = self.ensure_attached(state, target_id, false).await?;
        if let Some(world_id) = state.attached.get(target_id).and_then(|t| t.world_id) {
            return Ok((session_id, world_id));
        }
        // Never run automation helpers in the page's own context on setup failure.
        let world_id = self.create_isolated_world(state, &session_id).await?;
        Ok((session_id, world_id))
    }

    /// `ensure_isolated_world`, checked against the page: after a navigation this is the new page's world, and the old
    /// page's refs are gone.
    pub async fn ensure_current_world(
        &mut self,
        state: &mut SessionState,
        target_id: &str,
    ) -> Result<(String, i64), BrowseError> {
        let (session_id, world_id) = self.ensure_isolated_world(state, target_id).await?;
        self.cdp_call(
            state,
            "Runtime.evaluate",
            &json!({ "expression": "1", "returnByValue": true, "contextId": world_id }),
            Some(&session_id),
            false,
            5_000,
        )
        .await?;
        self.ensure_isolated_world(state, target_id).await
    }

    async fn create_isolated_world(
        &mut self,
        state: &mut SessionState,
        session_id: &str,
    ) -> Result<i64, BrowseError> {
        let frame_tree = self
            .call_once(
                state,
                "Page.getFrameTree",
                &json!({}),
                Some(session_id),
                false,
                5_000,
            )
            .await?;
        let frame_id = frame_tree
            .pointer("/frameTree/frame/id")
            .and_then(Value::as_str)
            .ok_or_else(|| BrowseError::failed("Missing main frame for isolated world."))?;
        let world = self
            .call_once(
                state,
                "Page.createIsolatedWorld",
                &json!({
                    "frameId": frame_id,
                    "worldName": self.world_name,
                    "grantUniveralAccess": false
                }),
                Some(session_id),
                false,
                5_000,
            )
            .await?;
        let world_id = world
            .get("executionContextId")
            .and_then(Value::as_i64)
            .ok_or_else(|| BrowseError::failed("Cannot create isolated world."))?;
        state
            .tab_of_session(session_id)
            .ok_or_else(|| BrowseError::failed("Tab detached while creating isolated world."))?
            .world_id = Some(world_id);
        Ok(world_id)
    }

    /// Evaluates an expression in a tab and gives back its value; what the expression throws is the error.
    pub async fn eval_in_tab(
        &mut self,
        state: &mut SessionState,
        tid: &str,
        expression: &str,
        isolated: bool,
        mutating: bool,
        timeout_ms: u64,
    ) -> Result<Value, BrowseError> {
        let (session, world_id) = if isolated {
            let (session, id) = self.ensure_isolated_world(state, tid).await?;
            (session, Some(id))
        } else {
            (self.ensure_attached(state, tid, mutating).await?, None)
        };
        let mut call_params = json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true,
        });
        if let Some(ctx) = world_id {
            call_params["contextId"] = json!(ctx);
        }
        let reply = self
            .cdp_call(
                state,
                "Runtime.evaluate",
                &call_params,
                Some(&session),
                mutating,
                timeout_ms,
            )
            .await?;
        evaluated_value(&reply)
    }

    /// Configures `--lean`, `--instant-motion`, and `--viewport` on an attached session tab.
    pub async fn configure_tab_options(
        &mut self,
        state: &mut SessionState,
        target_id: &str,
        lean: bool,
        instant_motion: bool,
        viewport: Option<(u32, u32)>,
    ) -> Result<(), BrowseError> {
        let session_id = self.ensure_attached(state, target_id, true).await?;
        let current = state
            .tab_options
            .get(target_id)
            .copied()
            .unwrap_or_default();
        let changes = TabOptions {
            lean: lean && !current.lean,
            instant_motion: instant_motion && !current.instant_motion,
            viewport: viewport.filter(|size| Some(*size) != current.viewport),
        };
        if changes != TabOptions::default() {
            self.apply_tab_options(state, &session_id, changes).await?;
            state.tab_options.insert(
                target_id.to_owned(),
                TabOptions {
                    lean: lean || current.lean,
                    instant_motion: instant_motion || current.instant_motion,
                    viewport: viewport.or(current.viewport),
                },
            );
        }
        Ok(())
    }

    async fn apply_tab_options(
        &mut self,
        state: &mut SessionState,
        session_id: &str,
        options: TabOptions,
    ) -> Result<(), BrowseError> {
        if options.lean {
            self.cdp_call(
                state,
                "Network.enable",
                &json!({}),
                Some(session_id),
                false,
                5_000,
            )
            .await?;
            self.cdp_call(
                state,
                "Network.setBlockedURLs",
                &json!({ "urls": LEAN_BLOCKED_URLS }),
                Some(session_id),
                true,
                5_000,
            )
            .await?;
        }
        if options.instant_motion {
            self.cdp_call(
                state,
                "Page.enable",
                &json!({}),
                Some(session_id),
                false,
                5_000,
            )
            .await?;
            self.cdp_call(
                state,
                "Page.addScriptToEvaluateOnNewDocument",
                &json!({ "source": INSTANT_MOTION_SCRIPT }),
                Some(session_id),
                true,
                5_000,
            )
            .await?;
            self.cdp_call(
                state,
                "Runtime.evaluate",
                &json!({ "expression": INSTANT_MOTION_SCRIPT, "returnByValue": true }),
                Some(session_id),
                true,
                5_000,
            )
            .await?;
        }
        if let Some((w, h)) = options.viewport {
            self.cdp_call(
                state,
                "Emulation.setDeviceMetricsOverride",
                &json!({
                    "width": w,
                    "height": h,
                    "deviceScaleFactor": 1,
                    "mobile": false
                }),
                Some(session_id),
                true,
                5_000,
            )
            .await?;
        }
        Ok(())
    }

    /// Bounded cleanup (<= 150ms) releasing any held keys, mouse buttons, or active drags when a
    /// client disconnects mid-command (Ctrl-C).
    pub async fn release_held_inputs(&mut self, state: &mut SessionState) {
        if state.held.is_empty() {
            return;
        }
        let held = std::mem::take(&mut state.held);
        let Some(cdp) = self.cdp.clone().filter(|c| !c.is_closed()) else {
            return;
        };
        let Some(session_id) = held.target_session.as_deref() else {
            return;
        };
        let _ = tokio::time::timeout(Duration::from_millis(150), async {
            if let Some(button) = held.mouse_button {
                let _ = cdp
                    .call(
                        "Input.dispatchMouseEvent",
                        &json!({
                            "type": "mouseReleased",
                            "x": state.mouse.0,
                            "y": state.mouse.1,
                            "button": button,
                            "clickCount": 1
                        }),
                        Some(session_id),
                        100,
                    )
                    .await;
            }
            let mut keys = held.keys;
            while let Some(key) = keys.pop() {
                let _ = cdp
                    .call(
                        "Input.dispatchKeyEvent",
                        &key.up(modifiers_of(&keys)),
                        Some(session_id),
                        100,
                    )
                    .await;
            }
            if held.dragging {
                let _ = cdp
                    .call(
                        "Input.dispatchDragEvent",
                        &json!({
                            "type": "dragCancel",
                            "x": state.mouse.0,
                            "y": state.mouse.1,
                            "data": { "items": [], "dragOperationsMask": 0 }
                        }),
                        Some(session_id),
                        100,
                    )
                    .await;
                let _ = cdp
                    .call(
                        "Input.setInterceptDrags",
                        &json!({ "enabled": false }),
                        Some(session_id),
                        100,
                    )
                    .await;
            }
        })
        .await;
    }
}
