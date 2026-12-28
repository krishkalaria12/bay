//! Full page diagnostics suite for `bay browse`:
//! `console`, `errors`, `issues`, `styles`, `vitals`, `perf`, `a11y`, `network`, `diff`, `pdf`,
//! safe `cdp`, and WebMCP `tools` / `tool`.

use base64::Engine as _;
use serde_json::{Value, json};

use super::cdp::{BrowseError, WarmCdp};
use super::locators::element_expression;
use super::render::snapshot_diff;
use super::snapshot::{SnapshotOptions, capture_snapshot};
use super::state::SessionState;

/// Collects console and error diagnostics from the active page. The domains are on only while this runs: turning them
/// on is what makes Chromium replay the messages it kept, so the next command gets them too.
pub async fn cmd_console(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, false).await?;
    let wait_ms = params
        .get("waitMs")
        .and_then(Value::as_u64)
        .unwrap_or(150)
        .min(10_000);
    let errors_only = params
        .get("errorsOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let conn = cdp.ensure_connected(state, false).await?;
    let (_sub, mut rx) = conn.subscribe();
    let _ = cdp
        .cdp_call(
            state,
            "Runtime.enable",
            &json!({}),
            Some(&session),
            false,
            5_000,
        )
        .await;
    let _ = cdp
        .cdp_call(
            state,
            "Log.enable",
            &json!({}),
            Some(&session),
            false,
            5_000,
        )
        .await;

    let mut entries = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, rx.recv()).await {
            Ok(Some(ev)) => {
                if ev.get("sessionId").and_then(Value::as_str) != Some(session.as_str()) {
                    continue;
                }
                let method = ev.get("method").and_then(Value::as_str).unwrap_or("");
                if method == "Runtime.exceptionThrown" {
                    entries.push(json!({
                        "kind": "exception",
                        "details": ev.pointer("/params/exceptionDetails"),
                    }));
                } else if method == "Runtime.consoleAPICalled" {
                    let level = ev
                        .pointer("/params/type")
                        .and_then(Value::as_str)
                        .unwrap_or("log");
                    if !errors_only || matches!(level, "error" | "assert") {
                        entries.push(json!({
                            "kind": "console",
                            "level": level,
                            "args": ev.pointer("/params/args"),
                        }));
                    }
                } else if method == "Log.entryAdded" {
                    let level = ev
                        .pointer("/params/entry/level")
                        .and_then(Value::as_str)
                        .unwrap_or("info");
                    if !errors_only || level == "error" {
                        entries.push(json!({
                            "kind": "log",
                            "level": level,
                            "text": ev.pointer("/params/entry/text"),
                            "source": ev.pointer("/params/entry/source"),
                        }));
                    }
                }
            }
            _ => break,
        }
    }

    for method in ["Runtime.disable", "Log.disable"] {
        let _ = cdp
            .cdp_call(state, method, &json!({}), Some(&session), false, 2_000)
            .await;
    }

    Ok(json!({
        "targetId": target_id,
        "errorsOnly": errors_only,
        "entries": entries,
    }))
}

/// Collects DevTools Audits issues (CORS, CSP, cookie, mixed content) via `Audits.enable`.
pub async fn cmd_issues(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, false).await?;
    let wait_ms = params
        .get("waitMs")
        .and_then(Value::as_u64)
        .unwrap_or(200)
        .min(5_000);
    let conn = cdp.ensure_connected(state, false).await?;
    let (_sub, mut rx) = conn.subscribe();
    let _ = cdp
        .cdp_call(
            state,
            "Audits.enable",
            &json!({}),
            Some(&session),
            false,
            5_000,
        )
        .await?;

    let mut issues = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            break;
        }
        match tokio::time::timeout(rem, rx.recv()).await {
            Ok(Some(ev)) => {
                if ev.get("sessionId").and_then(Value::as_str) == Some(session.as_str())
                    && ev.get("method").and_then(Value::as_str) == Some("Audits.issueAdded")
                {
                    issues.push(ev.pointer("/params/issue").cloned().unwrap_or(Value::Null));
                }
            }
            _ => break,
        }
    }
    let _ = cdp
        .cdp_call(
            state,
            "Audits.disable",
            &json!({}),
            Some(&session),
            false,
            2_000,
        )
        .await;
    Ok(json!({ "targetId": target_id, "issues": issues }))
}

/// What `styles` reports when no `--props` name others.
const COMMON_STYLES: &[&str] = &[
    "display",
    "position",
    "width",
    "height",
    "margin",
    "padding",
    "color",
    "backgroundColor",
    "fontFamily",
    "fontSize",
    "fontWeight",
    "zIndex",
    "opacity",
    "overflow",
    "visibility",
    "pointerEvents",
];

/// The computed CSS styles of the element a locator matches (`bay browse styles <locator>`).
pub async fn cmd_styles(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let locator = params
        .get("selector")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BrowseError::bad_request("styles requires a locator/selector."))?;
    let named: Vec<&str> = params
        .get("props")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let props = if named.is_empty() {
        COMMON_STYLES
    } else {
        &named
    };
    let element = element_expression(cdp, state, target_id, locator).await?;
    let expr = format!(
        r#"(() => {{
  const el = {element};
  if (!el) return null;
  const st = getComputedStyle(el);
  const value = (k) => k.startsWith('--') ? st.getPropertyValue(k) : st[k] ?? null;
  return Object.fromEntries({}.map((k) => [k, value(k)]));
}})()"#,
        json!(props)
    );
    let styles = cdp
        .eval_in_tab(state, target_id, &expr, true, false, 5_000)
        .await?;
    if styles.is_null() {
        return Err(BrowseError::new(
            "not_found",
            format!("No element matched '{locator}'."),
        ));
    }
    Ok(json!({ "targetId": target_id, "selector": locator, "styles": styles }))
}

/// Measures Web Vitals & Navigation Timing (`TTFB`, `FCP`, `LCP`, `CLS`, `DOMInteractive`, `Load`).
pub async fn cmd_vitals(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> Result<Value, BrowseError> {
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let expr = r#"(async () => {
  const nav = performance.getEntriesByType('navigation')[0];
  const paints = Object.fromEntries(performance.getEntriesByType('paint').map(p => [p.name, Math.round(p.startTime)]));
  const entries = type => new Promise(resolve => {
    if (!globalThis.PerformanceObserver?.supportedEntryTypes.includes(type)) return resolve([]);
    const observer = new PerformanceObserver(list => finish(list.getEntries()));
    const finish = records => {
      clearTimeout(timer);
      observer.disconnect();
      resolve(records);
    };
    const timer = setTimeout(() => finish(observer.takeRecords()), 100);
    observer.observe({ type, buffered: true });
  });
  const [lcp, shifts] = await Promise.all([entries('largest-contentful-paint'), entries('layout-shift')]);
  let first = -Infinity, last = -Infinity, sum = 0, cls = 0;
  for (const e of shifts) {
    if (e.hadRecentInput) continue;
    if (e.startTime - last >= 1000 || e.startTime - first >= 5000) {
      first = e.startTime;
      sum = 0;
    }
    last = e.startTime;
    sum += e.value;
    cls = Math.max(cls, sum);
  }
  return {
    url: location.href,
    ttfbMs: nav ? Math.round(nav.responseStart - nav.requestStart) : null,
    domInteractiveMs: nav ? Math.round(nav.domInteractive) : null,
    loadMs: nav ? Math.round(nav.loadEventEnd) : null,
    fcpMs: paints['first-contentful-paint'] ?? null,
    lcpMs: lcp.length ? Math.round(lcp[lcp.length - 1].startTime) : null,
    cls: shifts.length ? Math.round(cls * 10000) / 10000 : null,
    resources: performance.getEntriesByType('resource').length,
    domNodes: document.getElementsByTagName('*').length,
  };
})()"#;
    let ep = json!({ "contextId": world_id, "expression": expr, "returnByValue": true, "awaitPromise":true });
    let vitals = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok(json!({ "targetId": target_id, "vitals": vitals }))
}

/// Reads Chromium `Performance.getMetrics`.
pub async fn cmd_perf(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, false).await?;
    let _ = cdp
        .cdp_call(
            state,
            "Performance.enable",
            &json!({}),
            Some(&session),
            false,
            5_000,
        )
        .await;
    let metrics = cdp
        .cdp_call(
            state,
            "Performance.getMetrics",
            &json!({}),
            Some(&session),
            false,
            5_000,
        )
        .await?;
    Ok(json!({
        "targetId": target_id,
        "metrics": metrics.get("metrics").cloned().unwrap_or_else(|| json!([])),
    }))
}

/// Runs fast structural accessibility checks (missing alt, unlabeled controls, heading jumps,
/// missing landmarks/lang).
pub async fn cmd_a11y(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
) -> Result<Value, BrowseError> {
    let (session, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let expr = r#"(() => {
  const issues = [];
  if (!document.documentElement.lang) issues.push({ rule: 'html-has-lang', severity: 'moderate', message: '<html> is missing a lang attribute.' });
  if (!document.querySelector('main,[role="main"]')) issues.push({ rule: 'landmark-main', severity: 'moderate', message: 'Page has no <main> landmark.' });
  let missingAlt = 0;
  for (const img of document.querySelectorAll('img')) {
    if (!img.hasAttribute('alt')) missingAlt++;
  }
  if (missingAlt) issues.push({ rule: 'image-alt', severity: 'serious', count: missingAlt, message: `${missingAlt} <img> element(s) missing alt attribute.` });
  let unlabeledButtons = 0;
  for (const b of document.querySelectorAll('button,[role="button"]')) {
    const label = (b.getAttribute('aria-label') || b.getAttribute('title') || b.innerText || b.textContent || '').trim();
    if (!label) unlabeledButtons++;
  }
  if (unlabeledButtons) issues.push({ rule: 'button-name', severity: 'critical', count: unlabeledButtons, message: `${unlabeledButtons} button(s) have no accessible name.` });
  let unlabeledInputs = 0;
  for (const inp of document.querySelectorAll('input:not([type="hidden"]):not([type="submit"]):not([type="button"]),textarea,select')) {
    const hasLabel = Boolean(inp.getAttribute('aria-label') || inp.getAttribute('aria-labelledby') || inp.closest('label') || (inp.id && document.querySelector(`label[for="${CSS.escape(inp.id)}"]`)));
    if (!hasLabel) unlabeledInputs++;
  }
  if (unlabeledInputs) issues.push({ rule: 'label', severity: 'critical', count: unlabeledInputs, message: `${unlabeledInputs} form control(s) missing an associated label.` });
  const levels = [...document.querySelectorAll('h1,h2,h3,h4,h5,h6')].map(h => parseInt(h.tagName[1], 10));
  for (let i = 1; i < levels.length; i++) {
    if (levels[i] > levels[i - 1] + 1) {
      issues.push({ rule: 'heading-order', severity: 'moderate', message: `Heading level jumped from h${levels[i - 1]} to h${levels[i]}.` });
      break;
    }
  }
  return { url: location.href, passed: issues.length === 0, issueCount: issues.length, issues };
})()"#;
    let ep = json!({ "contextId": world_id, "expression": expr, "returnByValue": true });
    let report = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok(json!({ "targetId": target_id, "audit": report }))
}

/// Network inspection & URL blocking (`network requests|route`).
pub async fn cmd_network(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("requests");
    let session = cdp
        .ensure_attached(state, target_id, action == "route")
        .await?;
    if action == "route" {
        let patterns: Vec<String> = params
            .get("block")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        let _ = cdp
            .cdp_call(
                state,
                "Network.enable",
                &json!({}),
                Some(&session),
                false,
                5_000,
            )
            .await;
        let _ = cdp
            .cdp_call(
                state,
                "Network.setBlockedURLs",
                &json!({ "urls": patterns }),
                Some(&session),
                true,
                5_000,
            )
            .await?;
        return Ok(json!({ "targetId": target_id, "blocked": patterns }));
    }

    // Read Resource Timing API entries from the page (zero Network.enable overhead, never leaks auth/cookies!).
    let (_, world_id) = cdp.ensure_isolated_world(state, target_id).await?;
    let expr = r#"(() => performance.getEntriesByType('resource').slice(-100).map(r => ({
  name: r.name,
  initiatorType: r.initiatorType,
  durationMs: Math.round(r.duration),
  transferSize: r.transferSize || 0,
  status: r.responseStatus || null
})))()"#;
    let ep = json!({ "contextId": world_id, "expression": expr, "returnByValue": true });
    let requests = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &ep,
            Some(&session),
            false,
            10_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(json!({ "targetId": target_id, "requests": requests }))
}

/// Prints the current page to PDF via `Page.printToPDF` (`ReturnAsBase64`).
pub async fn cmd_pdf(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let session = cdp.ensure_attached(state, target_id, false).await?;
    let landscape = params
        .get("landscape")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let reply = cdp
        .cdp_call(
            state,
            "Page.printToPDF",
            &json!({
                "landscape": landscape,
                "printBackground": true,
                "transferMode": "ReturnAsBase64"
            }),
            Some(&session),
            false,
            30_000,
        )
        .await?;
    let data = reply
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowseError::failed("Page.printToPDF returned no data"))?;
    if let Some(out_path) = params
        .get("out")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| BrowseError::failed(format!("invalid PDF base64: {e}")))?;
        std::fs::write(out_path, &bytes)
            .map_err(|e| BrowseError::failed(format!("couldn't write {out_path}: {e}")))?;
        return Ok(json!({ "targetId": target_id, "saved": out_path, "bytes": bytes.len() }));
    }
    Ok(json!({ "targetId": target_id, "data": data }))
}

/// Compares the current snapshot against the previous cached snapshot (`diff snapshot`).
pub async fn cmd_diff(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    data_dir: Option<&str>,
) -> Result<Value, BrowseError> {
    let prev = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.clone())
        .unwrap_or_default();
    let opts = SnapshotOptions {
        interactive_only: true,
        full: true,
        content_boundaries: false,
        ..SnapshotOptions::default()
    };
    let _ = capture_snapshot(cdp, state, target_id, &opts, data_dir).await?;
    let next = state
        .attached
        .get(target_id)
        .map(|t| t.last_snapshot_lines.clone())
        .unwrap_or_default();
    let diff = if prev.is_empty() {
        next.iter().map(|l| format!("+ {l}")).collect()
    } else {
        let mut changes = snapshot_diff(&prev, &next);
        if changes.is_empty() {
            changes.push("(no changes)".to_owned());
        }
        changes
    };
    Ok(json!({
        "targetId": target_id,
        "changes": diff,
    }))
}

/// Sends a raw safe CDP command through Bay's token policy (`bay browse cdp <method> [params]`).
pub async fn cmd_raw_cdp(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BrowseError::bad_request("cdp requires a method name."))?;
    let cdp_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
    let session = cdp.ensure_attached(state, target_id, true).await?;
    let result = cdp
        .cdp_call(state, method, &cdp_params, Some(&session), true, 15_000)
        .await?;
    Ok(json!({ "targetId": target_id, "method": method, "result": result }))
}

/// Discovers or invokes WebMCP page tools (`navigator.modelContext` / `application/webmcp+json`).
pub async fn cmd_webmcp(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    params: &Value,
) -> Result<Value, BrowseError> {
    let (session, _) = cdp.ensure_isolated_world(state, target_id).await?;
    let tool_name = params.get("name").and_then(Value::as_str);
    let expr = if let Some(name) = tool_name {
        let name_json = serde_json::to_string(name).unwrap_or_default();
        let input_json = serde_json::to_string(params.get("input").unwrap_or(&json!({})))
            .unwrap_or_else(|_| "{}".into());
        format!(
            r#"(async () => {{
  const mc = navigator.modelContext;
  if (!mc || typeof mc.executeTool !== 'function') return {{ ok: false, error: 'WebMCP navigator.modelContext.executeTool is not present on this page.' }};
  const result = await mc.executeTool({name_json}, {input_json});
  return {{ ok: true, result }};
}})()"#
        )
    } else {
        r#"(() => {
  const tools = [];
  if (navigator.modelContext && typeof navigator.modelContext.listTools === 'function') {
    try { tools.push(...navigator.modelContext.listTools()); } catch {}
  }
  for (const s of document.querySelectorAll('script[type="application/webmcp+json"]')) {
    try {
      const parsed = JSON.parse(s.textContent || '{}');
      if (Array.isArray(parsed.tools)) tools.push(...parsed.tools);
    } catch {}
  }
  return { tools };
})()"#
            .to_owned()
    };
    let result = cdp
        .cdp_call(
            state,
            "Runtime.evaluate",
            &json!({ "expression": expr, "returnByValue": true, "awaitPromise": true }),
            Some(&session),
            tool_name.is_some(),
            15_000,
        )
        .await?
        .pointer("/result/value")
        .cloned()
        .unwrap_or_else(|| json!({ "tools": [] }));
    Ok(json!({ "targetId": target_id, "webmcp": result }))
}
