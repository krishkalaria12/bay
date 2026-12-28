use super::platform::route;
use serde_json::{Value, json};
use std::path::PathBuf;

pub(super) async fn execute_tool(tool: &str, params: &Value) -> Result<Value, String> {
    match tool {
        "list_apps" => list_apps().await,
        "list_windows" => list_windows(params.get("app").and_then(Value::as_str)).await,
        "accessibility_tree" => {
            accessibility_tree(
                params.get("app").and_then(Value::as_str),
                params.get("maxDepth").and_then(Value::as_u64).unwrap_or(4),
            )
            .await
        }
        "screenshot" => {
            desktop_screenshot(
                params.get("out").and_then(Value::as_str),
                display_args(params)?,
            )
            .await
        }
        "focus_app" => {
            let app = req_str(params, "app")?;
            focus_app(app).await
        }
        "open_app" => {
            let app = req_str(params, "app")?;
            open_app(app).await
        }
        "click" | "scroll" => {
            let script = pointer_script(tool, params)?;
            run_jxa(&script).await?;
            if tool == "click" {
                Ok(json!({"clicked":true,"x":params["x"],"y":params["y"],"route":route(false)}))
            } else {
                Ok(
                    json!({"scrolled":true,"dx":params.get("dx").cloned().unwrap_or(json!(0)),"dy":params.get("dy").cloned().unwrap_or(json!(-300)),"route":route(false)}),
                )
            }
        }
        "type_text" => {
            let text = req_str(params, "text")?;
            desktop_type(text).await
        }
        "press_key" => {
            let key = req_str(params, "key")?;
            desktop_press_key(key).await
        }
        other => Err(format!("unknown computer tool '{other}'")),
    }
}

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("'{key}' is required"))
}

async fn list_apps() -> Result<Value, String> {
    let script = r#"const se = Application('System Events');
const procs = se.applicationProcesses.whose({ backgroundOnly: false })();
JSON.stringify(procs.map(p => ({ name: p.name(), pid: p.unixId(), bundleId: p.bundleIdentifier(), frontmost: p.frontmost() })));"#;
    let out = run_jxa(script).await?;
    let apps: Value = serde_json::from_str(&out).map_err(|err| err.to_string())?;
    Ok(json!({ "route": route(false), "apps": apps }))
}

async fn list_windows(app_filter: Option<&str>) -> Result<Value, String> {
    let filter_json = serde_json::to_string(&app_filter).unwrap_or_else(|_| "null".into());
    let script = format!(
        r#"const filter = {filter_json};
const se = Application('System Events');
const procs = se.applicationProcesses.whose({{ backgroundOnly: false }})();
const out = [];
for (const p of procs) {{
  const name = p.name();
  if (filter && name.toLowerCase() !== filter.toLowerCase()) continue;
  for (const w of p.windows()) {{
    try {{
      out.push({{ app: name, title: w.name(), position: w.position(), size: w.size() }});
    }} catch {{}}
  }}
}}
JSON.stringify(out);"#
    );
    let out = run_jxa(&script).await?;
    let windows: Value = serde_json::from_str(&out).map_err(|err| err.to_string())?;
    Ok(json!({ "route": route(false), "windows": windows }))
}

async fn accessibility_tree(app: Option<&str>, max_depth: u64) -> Result<Value, String> {
    let app_json = serde_json::to_string(&app).unwrap_or_else(|_| "null".into());
    let depth = max_depth.min(8);
    let script = format!(
        r#"const targetApp = {app_json};
const maxD = {depth};
const se = Application('System Events');
const proc = targetApp ? se.applicationProcesses.byName(targetApp) : se.applicationProcesses.whose({{ frontmost: true }})[0];
function walk(el, d) {{
  if (d > maxD) return null;
  let role = '', title = '';
  try {{ role = el.role(); }} catch {{}}
  try {{ title = el.title() || el.description() || ''; }} catch {{}}
  const children = [];
  if (d < maxD) {{
    try {{
      for (const c of el.uiElements().slice(0, 40)) {{
        const sub = walk(c, d + 1);
        if (sub) children.push(sub);
      }}
    }} catch {{}}
  }}
  return {{ role, title, children }};
}}
const wins = proc.windows().slice(0, 3).map(w => walk(w, 0)).filter(Boolean);
JSON.stringify({{ app: proc.name(), windows: wins }});"#
    );
    let out = run_jxa(&script).await?;
    let tree: Value = serde_json::from_str(&out).map_err(|err| err.to_string())?;
    Ok(json!({ "route": route(false), "tree": tree }))
}

fn display_args(params: &Value) -> Result<Vec<String>, String> {
    let Some(display) = params.get("display") else {
        return Ok(Vec::new());
    };
    let n = display
        .as_u64()
        .filter(|n| (1..=i32::MAX as u64).contains(n))
        .ok_or("display must be a positive integer")?;
    Ok(vec!["-D".to_owned(), n.to_string()])
}

async fn desktop_screenshot(out_path: Option<&str>, display: Vec<String>) -> Result<Value, String> {
    let target = out_path
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("bay-computer-shot.png"));
    let status = tokio::process::Command::new("screencapture")
        .args(["-x", "-t", "png"])
        .args(display)
        .arg(&target)
        .status()
        .await
        .map_err(|e| format!("screencapture failed: {e}"))?;
    if !status.success() {
        return Err("screencapture failed (check Screen Recording permission)".to_owned());
    }
    let bytes = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
    Ok(json!({ "saved": target.to_string_lossy(), "bytes": bytes, "route": route(false) }))
}

async fn focus_app(app: &str) -> Result<Value, String> {
    let app_json = serde_json::to_string(app).unwrap_or_default();
    let _ = run_jxa(&format!("Application({app_json}).activate(); 'ok';")).await?;
    Ok(json!({ "focused": app, "route": route(false) }))
}

async fn open_app(app: &str) -> Result<Value, String> {
    let status = tokio::process::Command::new("open")
        .args(["-a", app])
        .status()
        .await
        .map_err(|e| format!("open -a failed: {e}"))?;
    if !status.success() {
        return Err(format!("couldn't launch application '{app}'"));
    }
    Ok(json!({ "opened": app, "route": route(false) }))
}

fn pointer_script(tool: &str, params: &Value) -> Result<String, String> {
    let coord = |key: &str| params[key].as_f64().ok_or("Expected numeric x and y.");
    let (x, y) = (coord("x")?, coord("y")?);
    let mut script = format!(
        r#"ObjC.import('CoreGraphics');
if (!$.CGPreflightPostEventAccess) ObjC.bindFunction('CGPreflightPostEventAccess', ['bool', []]);
if (!$.CGPreflightPostEventAccess()) throw Error('Accessibility permission required');
const pt = {{ x: {x}, y: {y} }};
"#
    );
    if tool == "scroll" {
        let delta = |key: &str, default: i32| match params.get(key) {
            None => Ok(default),
            Some(value) => value
                .as_f64()
                .filter(|n| *n >= i32::MIN as f64 && *n <= i32::MAX as f64)
                .map(|n| n.round() as i32)
                .ok_or("Invalid scroll distance."),
        };
        let (dx, dy) = (delta("dx", 0)?, delta("dy", -300)?);
        if dx == 0 && dy == 0 {
            return Err("Scroll distance must be nonzero.".into());
        }
        script.push_str(&format!(r#"const wheel = $.CGEventCreateScrollWheelEvent2(null, $.kCGScrollEventUnitPixel, 2, {dy}, {dx}, 0);
if (!wheel) throw Error('Cannot create scroll event');
$.CGEventSetLocation(wheel, pt);
$.CGEventPost($.kCGHIDEventTap, wheel);"#));
    } else {
        let side = match params.get("button") {
            None => "Left",
            Some(v) if v == "left" => "Left",
            Some(v) if v == "right" => "Right",
            _ => return Err("Expected left or right button.".into()),
        };
        let count = match params.get("count") {
            None => 1,
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=3).contains(n))
                .ok_or("Expected a click count from 1 to 3.")?,
        };
        script.push_str(&format!(r#"for (let i = 1; i <= {count}; i++) {{
  const down = $.CGEventCreateMouseEvent(null, $.kCGEvent{side}MouseDown, pt, $.kCGMouseButton{side});
  const up = $.CGEventCreateMouseEvent(null, $.kCGEvent{side}MouseUp, pt, $.kCGMouseButton{side});
  if (!down || !up) throw Error('Cannot create mouse event');
  for (const event of [down, up]) {{
    $.CGEventSetIntegerValueField(event, $.kCGMouseEventClickState, i);
    $.CGEventPost($.kCGHIDEventTap, event);
  }}
}}"#));
    }
    Ok(script)
}

async fn desktop_type(text: &str) -> Result<Value, String> {
    let txt_json = serde_json::to_string(text).unwrap_or_default();
    let _ = run_jxa(&format!(
        "Application('System Events').keystroke({txt_json}); 'ok';"
    ))
    .await?;
    Ok(json!({ "typed": text.len(), "route": route(false) }))
}

fn key_script(key: &str) -> Result<String, String> {
    let lower = key.to_ascii_lowercase();
    let mut parts = lower.split('+');
    let key = parts.next_back().unwrap_or_default();
    let mut modifiers = Vec::new();
    for part in parts {
        modifiers.push(match part {
            "cmd" | "command" => "command down",
            "shift" => "shift down",
            "ctrl" | "control" => "control down",
            "alt" | "option" => "option down",
            _ => return Err("Unknown key modifier.".into()),
        });
    }
    let code = match key {
        "return" | "enter" => 36,
        "tab" => 48,
        "space" => 49,
        "backspace" | "delete" => 51,
        "escape" | "esc" => 53,
        "arrowleft" | "left" => 123,
        "arrowright" | "right" => 124,
        "arrowdown" | "down" => 125,
        "arrowup" | "up" => 126,
        _ => -1,
    };
    let action = if code >= 0 {
        format!("keyCode({code}")
    } else if key.chars().count() == 1 {
        format!("keystroke({}", json!(key))
    } else {
        return Err("Unknown key name.".into());
    };
    let options = if modifiers.is_empty() {
        String::new()
    } else {
        format!(", {{using: {}}}", json!(modifiers))
    };
    Ok(format!("Application('System Events').{action}{options});"))
}

async fn desktop_press_key(key: &str) -> Result<Value, String> {
    run_jxa(&key_script(key)?).await?;
    Ok(json!({ "pressed": key, "route": route(false) }))
}

async fn run_jxa(script: &str) -> Result<String, String> {
    let out = tokio::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .output()
        .await
        .map_err(|e| format!("osascript failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_requests_preserve_parameters() {
        let double =
            pointer_script("click", &json!({"x":11,"y":25,"button":"right","count":2})).unwrap();
        assert!(
            double.contains("RightMouseDown")
                && double.contains("RightMouseUp")
                && double.contains("<= 2")
                && double.contains("MouseEventClickState")
        );
        assert!(pointer_script("click", &json!({"x":0,"y":0,"button":"bad"})).is_err());
        let scroll = pointer_script("scroll", &json!({"x":9,"y":19,"dy":-300,"dx":3})).unwrap();
        assert!(scroll.contains("CGEventSetLocation") && scroll.contains("-300, 3, 0"));
        let key = key_script("cmd+shift+k").unwrap();
        assert!(
            key.contains("command down") && key.contains("shift down") && !key.contains("cmd+")
        );
        assert!(key_script("bad+k").is_err());
        assert!(key_script("noSuchKey").is_err());
        assert_eq!(display_args(&json!({"display":2})).unwrap(), ["-D", "2"]);
        assert!(display_args(&json!({"display":0})).is_err());
    }
}
