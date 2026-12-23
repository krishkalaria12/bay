//! Saved Flows (`bay browse flow`):
//! - v1 read-only parameterized API flows (first-party GET JSON/HTML endpoints executed via
//!   same-origin `fetch()` inside the session tab — never storing cookies, auth headers, or secret
//!   inputs — with automatic JSON shape-drift checks).
//! - v2 action flows with ranked locators (`[testid, role, label, css]`) and `flow heal` that
//!   repairs broken locators against the live DOM.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::browsing::documents_root;
use crate::endpoint::data_root;

use super::act::{confirmed_check, confirmed_click, confirmed_fill, confirmed_select};
use super::cdp::{BrowseError, WarmCdp};
use super::locators::probe_locator;
use super::state::SessionState;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFlow {
    pub version: u32,
    pub name: String,
    pub kind: String, // "api" (v1 read-only) or "actions" (v2)
    pub origin: Option<String>,
    pub url_template: Option<String>,
    #[serde(default)]
    pub expected_keys: Vec<String>,
    #[serde(default)]
    pub steps: Vec<ActionFlowStep>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionFlowStep {
    pub cmd: String,
    /// Ranked candidate locators from strongest to weakest (testid -> role -> label -> css).
    #[serde(default)]
    pub locators: Vec<String>,
    #[serde(default)]
    pub value: Option<String>,
}

pub fn flows_dir(data_dir: Option<&str>) -> PathBuf {
    documents_root(&data_root(data_dir)).join("Flows")
}

pub fn validate_flow_name(name: &str) -> Result<String, BrowseError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(BrowseError::bad_request(
            "Flow name must be 1–64 ASCII letters, digits, '-' or '_'.",
        ));
    }
    Ok(trimmed.to_owned())
}

pub fn save_flow(data_dir: Option<&str>, flow: &SavedFlow) -> Result<PathBuf, BrowseError> {
    let name = validate_flow_name(&flow.name)?;
    let dir = flows_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|e| BrowseError::failed(format!("mkdir failed: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let path = dir.join(format!("{name}.json"));
    let body = serde_json::to_string_pretty(flow)
        .map_err(|e| BrowseError::failed(format!("serialize flow failed: {e}")))?;
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    fs::write(&tmp, body).map_err(|e| BrowseError::failed(format!("write flow failed: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        BrowseError::failed(format!("save flow failed: {e}"))
    })?;
    Ok(path)
}

pub fn load_flow(data_dir: Option<&str>, name: &str) -> Result<SavedFlow, BrowseError> {
    let name = validate_flow_name(name)?;
    let path = flows_dir(data_dir).join(format!("{name}.json"));
    let text = fs::read_to_string(&path)
        .map_err(|_| BrowseError::bad_request(format!("No saved flow '{name}' exists.")))?;
    serde_json::from_str(&text)
        .map_err(|e| BrowseError::failed(format!("Saved flow '{name}' is unreadable: {e}")))
}

pub fn list_flows(data_dir: Option<&str>) -> Value {
    let dir = flows_dir(data_dir);
    let mut flows = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && let Some(stem) = name.strip_suffix(".json")
                && let Ok(flow) = load_flow(data_dir, stem)
            {
                flows.push(json!({
                    "name": flow.name,
                    "version": flow.version,
                    "kind": flow.kind,
                    "origin": flow.origin,
                    "steps": flow.steps.len(),
                }));
            }
        }
    }
    json!({ "flows": flows })
}

pub fn delete_flow(data_dir: Option<&str>, name: &str) -> Result<Value, BrowseError> {
    let name = validate_flow_name(name)?;
    let path = flows_dir(data_dir).join(format!("{name}.json"));
    let existed = path.exists();
    if existed {
        fs::remove_file(&path)
            .map_err(|e| BrowseError::failed(format!("couldn't delete flow '{name}': {e}")))?;
    }
    Ok(json!({ "deleted": existed, "name": name }))
}

/// Extracts sorted top-level JSON keys for shape-drift verification.
pub fn json_shape_keys(value: &Value) -> Vec<String> {
    let mut keys = BTreeSet::new();
    match value {
        Value::Object(map) => {
            for k in map.keys() {
                keys.insert(k.clone());
            }
        }
        Value::Array(arr) => {
            if let Some(Value::Object(first)) = arr.first() {
                for k in first.keys() {
                    keys.insert(k.clone());
                }
            }
        }
        _ => {}
    }
    keys.into_iter().collect()
}

/// Substitutes `{{param}}` placeholders in a URL template or action value.
pub fn substitute_vars(template: &str, vars: &Map<String, Value>) -> String {
    let mut out = template.to_owned();
    for (k, v) in vars {
        let rep = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out = out.replace(&format!("{{{{{k}}}}}"), &rep);
    }
    out
}

fn flow_origin(origin: &str) -> Result<String, BrowseError> {
    Url::parse(origin)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| url.origin().ascii_serialization())
        .ok_or_else(|| BrowseError::bad_request("Flow origin must be an HTTP or HTTPS origin."))
}

/// Executes a saved v1 API flow or v2 action flow inside the warm daemon.
pub async fn run_flow(
    cdp: &mut WarmCdp,
    state: &mut SessionState,
    target_id: &str,
    data_dir: Option<&str>,
    name: &str,
    vars: &Map<String, Value>,
    heal: bool,
) -> Result<Value, BrowseError> {
    let mut flow = load_flow(data_dir, name)?;

    let origin = flow.origin.as_deref().map(flow_origin).transpose()?;
    if flow.kind == "api" {
        let tpl = flow
            .url_template
            .as_deref()
            .ok_or_else(|| BrowseError::failed("API flow is missing urlTemplate."))?;
        let url = substitute_vars(tpl, vars);
        let url_json = json!(url);
        let expected = json!(origin);
        let expr = format!(
            r#"(async () => {{
  const expected = {expected};
  const endpoint = new URL({url_json}, location.href);
  if (location.origin === 'null' || (expected && expected !== location.origin) ||
      endpoint.origin !== location.origin) return {{ refused: true }};
  const res = await fetch(endpoint.href, {{ mode: 'same-origin', credentials: 'same-origin' }});
  const ct = (res.headers.get('content-type') || '').toLowerCase();
  const text = await res.text();
  let data = text;
  if (ct.includes('application/json')) {{
    try {{ data = JSON.parse(text); }} catch {{}}
  }}
  return {{ ok: res.ok, status: res.status, data }};
}})()"#
        );
        let mut reply = cdp
            .eval_in_tab(state, target_id, &expr, true, false, 20_000)
            .await?;
        if reply["refused"] == true {
            return Err(BrowseError::new(
                "cross_origin_refused",
                "Flow and endpoint must match the current page's origin.",
            ));
        }
        if reply["ok"] != true {
            return Err(BrowseError::failed(format!(
                "API flow failed (HTTP {}).",
                reply["status"]
            )));
        }
        let data = reply["data"].take();
        let actual_keys = json_shape_keys(&data);
        let missing: Vec<String> = flow
            .expected_keys
            .iter()
            .filter(|k| !actual_keys.contains(k))
            .cloned()
            .collect();
        let shape_drift = !missing.is_empty();
        return Ok(json!({
            "flow": flow.name,
            "kind": "api",
            "url": url,
            "status": reply.get("status"),
            "shapeDrift": shape_drift,
            "missingKeys": missing,
            "data": data,
        }));
    }

    if flow.kind != "actions" {
        return Err(BrowseError::bad_request(
            "Flow kind must be 'api' or 'actions'.",
        ));
    }
    // v2 action flow with ranked locator fallback and optional `flow heal`.
    let mut step_results = Vec::with_capacity(flow.steps.len());
    let mut healed_any = false;
    for step in &mut flow.steps {
        // An earlier action may have navigated the session tab.
        if let Some(origin) = &origin {
            let current = cdp
                .eval_in_tab(state, target_id, "location.origin", true, false, 5_000)
                .await?;
            if current.as_str() != Some(origin.as_str()) {
                return Err(BrowseError::new(
                    "cross_origin_refused",
                    "This action flow belongs to another origin.",
                ));
            }
        }
        let mut chosen_locator: Option<String> = None;
        let mut fallback_used = false;
        for (idx, candidate) in step.locators.iter().enumerate() {
            if let Ok(probe) =
                probe_locator(cdp, state, target_id, candidate, step.cmd == "fill").await
                && probe.get("found").and_then(Value::as_bool) == Some(true)
            {
                chosen_locator = Some(candidate.clone());
                fallback_used = idx > 0;
                break;
            }
        }
        let Some(locator) = chosen_locator else {
            return Err(BrowseError::new(
                "not_found",
                format!(
                    "Flow '{}' step '{}' matched none of its {} locator(s).",
                    flow.name,
                    step.cmd,
                    step.locators.len()
                ),
            ));
        };
        if heal && fallback_used {
            // Promote working locator to primary slot and persist!
            step.locators.retain(|l| l != &locator);
            step.locators.insert(0, locator.clone());
            healed_any = true;
        }
        let val = step
            .value
            .as_deref()
            .map(|v| substitute_vars(v, vars))
            .unwrap_or_default();
        let res = match step.cmd.as_str() {
            "click" => {
                confirmed_click(
                    cdp,
                    state,
                    target_id,
                    &json!({ "selector": locator }),
                    false,
                    data_dir,
                )
                .await?
            }
            "fill" => {
                confirmed_fill(cdp, state, target_id, &locator, &val, false, data_dir).await?
            }
            "select" => {
                confirmed_select(cdp, state, target_id, &locator, &val, false, data_dir).await?
            }
            "check" | "uncheck" => {
                confirmed_check(
                    cdp,
                    state,
                    target_id,
                    &locator,
                    step.cmd == "check",
                    false,
                    data_dir,
                )
                .await?
            }
            other => {
                return Err(BrowseError::bad_request(format!(
                    "Unsupported action flow step '{other}'."
                )));
            }
        };
        step_results.push(json!({
            "cmd": step.cmd,
            "locator": locator,
            "healed": heal && fallback_used,
            "result": res,
        }));
    }

    if healed_any {
        save_flow(data_dir, &flow)?;
    }

    Ok(json!({
        "flow": flow.name,
        "kind": "actions",
        "healed": healed_any,
        "steps": step_results,
    }))
}
