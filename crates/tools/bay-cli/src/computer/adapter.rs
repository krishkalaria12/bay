//! Bay's ten tools in terms of the desktop driver's. The same on Windows and Linux, and tested without a desktop.
use std::path::Path;

use serde_json::{Value, json};

use super::driver::{Connection, Refusal};
use crate::browse::short_sha256_hex;

/// One wheel step for this many of Bay's scroll pixels.
const STEP: f64 = 100.0;

pub async fn execute(
    driver: &mut Connection,
    tool: &str,
    params: &Value,
    desktop: &str,
) -> Result<Value, String> {
    let result = match tool {
        "list_apps" => list_apps(driver).await,
        "list_windows" => list_windows(driver, params).await,
        "accessibility_tree" => accessibility_tree(driver, params).await,
        "screenshot" => screenshot(driver, params).await,
        "focus_app" => focus_app(driver, params).await,
        "open_app" => open_app(driver, params).await,
        "click" => click(driver, params).await,
        "type_text" => type_text(driver, params).await,
        "press_key" => press_key(driver, params).await,
        "scroll" => scroll(driver, params).await,
        other => Err(format!("unknown computer tool '{other}'").into()),
    };
    result.map_err(|refusal| explain(refusal, desktop))
}

/// The driver's refusal in words that say what to do, where Bay knows it.
fn explain(refusal: Refusal, desktop: &str) -> String {
    let says = |word: &str| refusal.message.contains(word);
    let unanswered = says("foreground_timeout") || says("input_busy");
    match desktop {
        "gnome" | "kde" if unanswered => {
            "Your desktop is asking whether to allow remote interaction. Approve it, then try again."
                .into()
        }
        "sway" | "other" if unanswered || says("libei") => {
            "This desktop doesn’t let Bay type into whatever has focus. Pass an `element` from accessibility_tree, or use `--isolated`.".into()
        }
        _ => refusal.message,
    }
}

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("'{key}' is required"))
}

/// The windows a person can see, front first where the desktop says which that is.
async fn windows(driver: &mut Connection, app: Option<&str>) -> Result<Vec<Value>, Refusal> {
    let mut reply = driver.call("list_windows", json!({})).await?;
    let Value::Array(mut windows) = reply["windows"].take() else {
        return Err("The desktop driver returned no window list.".into());
    };
    windows.retain(|window| window["pid"].is_u64() && window["is_on_screen"] != false);
    if let Some(app) = app {
        let app = app.to_lowercase();
        let matches = |window: &Value, whole: bool| {
            ["app_name", "title"].iter().any(|key| {
                let name = window[*key].as_str().unwrap_or_default().to_lowercase();
                if whole {
                    name == app
                } else {
                    name.contains(&app)
                }
            })
        };
        // An exact name wins, so "Files" doesn't also find "Files Backup".
        let whole = windows.iter().any(|window| matches(window, true));
        windows.retain(|window| matches(window, whole));
    }
    windows.sort_by_key(|window| std::cmp::Reverse(window["z_index"].as_i64()));
    Ok(windows)
}

/// The window named by `window` or `app`, or the front one.
async fn window(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let app = params["app"].as_str();
    let mut found = windows(driver, app).await?;
    if let Some(id) = params.get("window") {
        found.retain(|window| window["window_id"] == *id);
        return found.pop().ok_or_else(|| "That window isn’t open.".into());
    }
    if app.is_none() && found.len() > 1 && found[0]["z_index"].is_null() {
        return Err(
            "This desktop doesn’t say which window is in front. Pass `app` or `window`.".into(),
        );
    }
    if found.is_empty() {
        return Err(match app {
            Some(app) => format!("{app} has no open window."),
            None => "No window is open.".to_owned(),
        }
        .into());
    }
    Ok(found.swap_remove(0))
}

async fn list_apps(driver: &mut Connection) -> Result<Value, Refusal> {
    // The driver's own list holds every process, kernel threads included.
    let mut apps: Vec<Value> = Vec::new();
    for window in windows(driver, None).await? {
        if apps.iter().all(|app| app["pid"] != window["pid"]) {
            apps.push(json!({ "name": window["app_name"], "pid": window["pid"] }));
        }
    }
    Ok(json!({ "apps": apps }))
}

async fn list_windows(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let windows: Vec<Value> = windows(driver, params["app"].as_str())
        .await?
        .iter()
        .map(|window| {
            json!({
                "window": window["window_id"],
                "app": window["app_name"],
                "pid": window["pid"],
                "title": window["title"],
                "position": [window["x"], window["y"]],
                "size": [window["width"], window["height"]],
            })
        })
        .collect();
    Ok(json!({ "windows": windows }))
}

/// A window's elements, always read to the full depth: their numbers then mean the same on every read.
async fn elements(
    driver: &mut Connection,
    pid: &Value,
    window: &Value,
) -> Result<(Vec<Value>, bool), Refusal> {
    let request = json!({
        "pid": pid,
        "window_id": window,
        "include_screenshot": false,
        // Without it the reply leaves out where each element is.
        "full_output": true,
    });
    let mut state = driver.call("get_window_state", request).await?;
    let partial = state["truncated"] == true || state["elements_complete"] == false;
    let Value::Array(mut elements) = state["elements"].take() else {
        return Ok((Vec::new(), partial));
    };
    name_from_text(
        &mut elements,
        state["tree_markdown"].as_str().unwrap_or_default(),
    );
    Ok((elements, partial))
}

/// A list row's words are plain text below it, which only the driver's outline shows. Gives such rows a label.
fn name_from_text(elements: &mut [Value], outline: &str) {
    let mut row: Option<(usize, &mut Value)> = None;
    let mut unnamed = elements
        .iter_mut()
        .filter(|element| element["label"].is_null() && element["is_password"] != true)
        .peekable();
    for line in outline.lines() {
        let words = line.trim_start();
        let indent = line.len() - words.len();
        let Some(words) = words.strip_prefix("- ") else {
            continue;
        };
        if let Some((index, _)) = words
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
        {
            let index = index.parse::<u64>().ok();
            row = unnamed
                .next_if(|element| element["element_index"].as_u64() == index)
                .map(|element| (indent, element));
        } else if let Some((depth, element)) = &mut row
            && indent > *depth
            && element["label"].is_null()
            && let Some((_, text)) = words.split_once(" = \"")
            && let Some((text, _)) = text.rsplit_once('"')
        {
            element["label"] = json!(text);
        }
    }
}

/// Names one element by its window, number and look. A changed window then fails to match instead of getting a wrong click.
fn handle(pid: &Value, window: &Value, element: &Value) -> String {
    let look = format!(
        "{}{}{}",
        element["role"], element["label"], element["frame"]
    );
    let look = short_sha256_hex(look.as_bytes(), 8);
    format!("{pid}/{window}/{}/{look}", element["element_index"])
}

async fn accessibility_tree(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let window = window(driver, params).await?;
    let (pid, id) = (&window["pid"], &window["window_id"]);
    let depth = params["maxDepth"].as_u64().unwrap_or(u64::MAX);
    let (elements, partial) = elements(driver, pid, id).await?;
    let elements: Vec<Value> = elements
        .iter()
        .filter(|element| element["depth"].as_u64().unwrap_or(0) <= depth)
        .map(|element| {
            let mut row = json!({
                "element": handle(pid, id, element),
                "role": element["role"],
                "depth": element["depth"],
            });
            for (key, name) in [("label", "title"), ("value", "value"), ("frame", "frame")] {
                let secret = key == "value" && element["is_password"] == true;
                if !element[key].is_null() && element[key] != "" && !secret {
                    row[name] = element[key].clone();
                }
            }
            row
        })
        .collect();
    Ok(json!({
        "app": window["app_name"],
        "window": id,
        "title": window["title"],
        "elements": elements,
        "partial": partial,
    }))
}

async fn screenshot(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    if !matches!(
        params.get("display").map(Value::as_u64),
        None | Some(Some(1))
    ) {
        return Err("Only display 1, the main one, can be captured.".into());
    }
    let out = match params["out"].as_str() {
        Some(path) => {
            std::path::absolute(path).map_err(|err| format!("Can’t use {path}: {err}"))?
        }
        None => std::env::temp_dir().join("bay-computer-shot.png"),
    };
    let one_window = params.get("window").is_some() || params.get("app").is_some();
    let window = if one_window {
        Some(window(driver, params).await?)
    } else {
        None
    };
    let state = capture(driver, window.as_ref(), &out).await?;
    let bytes = std::fs::metadata(&out).map_err(|err| format!("No screenshot was saved: {err}"))?;
    let mut reply = json!({
        "saved": out.to_string_lossy(),
        "bytes": bytes.len(),
        "size": [state["screenshot_width"], state["screenshot_height"]],
    });
    if let Some(window) = window {
        // Clicks use screen points: add this to a point in the picture.
        reply["position"] = json!([window["x"], window["y"]]);
    }
    Ok(reply)
}

/// Saves the screen, or one window, at full size.
async fn capture(
    driver: &mut Connection,
    window: Option<&Value>,
    out: &Path,
) -> Result<Value, Refusal> {
    let mut request = json!({
        "screenshot_out_file": out.to_string_lossy(),
        "max_image_dimension": 0,
    });
    let Some(window) = window else {
        return driver.call("get_desktop_state", request).await;
    };
    request["pid"] = window["pid"].clone();
    request["window_id"] = window["window_id"].clone();
    request["include_accessibility_tree"] = json!(false);
    driver.call("get_window_state", request).await
}

async fn focus_app(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let app = text(params, "app")?;
    let window = window(driver, params).await?;
    let request = json!({ "pid": window["pid"], "window_id": window["window_id"] });
    let reply = driver.call("bring_to_front", request).await?;
    // Windows names the window that ended up in front. It can refuse the change without an error.
    let front = &reply["front_window_id"];
    if !front.is_null() && *front != window["window_id"] {
        return Err(format!("{app} didn’t come to the front.").into());
    }
    Ok(json!({ "focused": window["app_name"], "window": window["window_id"] }))
}

async fn open_app(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let app = text(params, "app")?;
    let reply = driver.call("launch_app", json!({ "name": app })).await?;
    Ok(json!({ "opened": app, "pid": reply["pid"] }))
}

/// Finds the element a handle names in the window as it is now. The driver's own tokens end with its process.
async fn element(driver: &mut Connection, params: &Value) -> Result<Option<Value>, Refusal> {
    let Some(wanted) = params.get("element") else {
        return Ok(None);
    };
    let numbers = wanted.as_str().and_then(|wanted| {
        let mut parts = wanted.split('/').map(str::parse::<u64>);
        Some((json!(parts.next()?.ok()?), json!(parts.next()?.ok()?)))
    });
    let Some((pid, window)) = numbers else {
        return Err("Expected an element from accessibility_tree.".into());
    };
    let (elements, _) = elements(driver, &pid, &window).await?;
    let found = elements
        .iter()
        .find(|element| *wanted == handle(&pid, &window, element))
        .ok_or_else(|| {
            "That element changed or is gone. Read accessibility_tree again.".to_owned()
        })?;
    Ok(Some(
        json!({ "pid": pid, "window_id": window, "element_token": found["element_token"] }),
    ))
}

fn whole_screen() -> Value {
    json!({ "target": { "kind": "desktop", "display_id": "primary" } })
}

fn point(params: &Value, request: &mut Value) -> Result<(), String> {
    for key in ["x", "y"] {
        let value = params[key].as_f64().ok_or("Expected numeric x and y.")?;
        request[key] = json!(value);
    }
    Ok(())
}

/// Sends input. Screen points only count after a screenshot in the same session, so it takes one when that's missing.
async fn act(driver: &mut Connection, tool: &str, request: Value) -> Result<&'static str, Refusal> {
    let mut result = driver.call(tool, request.clone()).await;
    if matches!(&result, Err(refusal) if refusal.code == "screenshot_context_missing") {
        let shot = tempfile::Builder::new()
            .prefix("bay-computer-")
            .suffix(".png")
            .tempfile()
            .map_err(|err| format!("Couldn’t look at the screen first: {err}"))?;
        capture(driver, None, shot.path()).await?;
        result = driver.call(tool, request).await;
    }
    match result?["effect"].as_str() {
        Some("confirmed") => Ok("confirmed"),
        Some("suspected_noop") => {
            Err(format!("The app didn’t react to {}.", tool.replace('_', " ")).into())
        }
        // The driver sent it but couldn't read back what it did.
        _ => Ok("unconfirmed"),
    }
}

async fn click(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let mut request = match element(driver, params).await? {
        Some(request) => request,
        None => {
            let mut request = whole_screen();
            point(params, &mut request)?;
            request
        }
    };
    let button = params.get("button").map_or(Some("left"), Value::as_str);
    let Some(button @ ("left" | "right")) = button else {
        return Err("Expected left or right button.".into());
    };
    let count = params.get("count").map_or(Some(1), Value::as_u64);
    let Some(count @ 1..=3) = count else {
        return Err("Expected a click count from 1 to 3.".into());
    };
    request["button"] = json!(button);
    request["count"] = json!(count);
    let effect = act(driver, "click", request).await?;
    Ok(json!({ "clicked": true, "effect": effect }))
}

async fn type_text(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let text = text(params, "text")?;
    let mut request = element(driver, params).await?.unwrap_or_else(whole_screen);
    request["text"] = json!(text);
    let effect = act(driver, "type_text", request).await?;
    Ok(json!({ "typed": text.chars().count(), "effect": effect }))
}

/// `ctrl+shift+t` as the driver's key and modifiers.
fn shortcut(keys: &str) -> Result<(String, Vec<&'static str>), String> {
    // A last "+" is the key itself, as in "ctrl++".
    let (modifiers, key) = match keys.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => keys.rsplit_once('+').unwrap_or(("", keys)),
    };
    let modifiers = modifiers
        .split('+')
        .filter(|part| !part.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Ok("ctrl"),
            "shift" => Ok("shift"),
            "alt" | "option" => Ok("alt"),
            "super" | "win" | "meta" if cfg!(windows) => Ok("win"),
            "super" | "win" | "meta" => Ok("super"),
            "cmd" | "command" => {
                Err("This system has no Command key. Use ctrl or super.".to_owned())
            }
            _ => Err(format!("Unknown key modifier '{part}'.")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let lower = key.to_ascii_lowercase();
    let key = match lower.as_str() {
        "esc" => "escape",
        "arrowleft" => "left",
        "arrowright" => "right",
        "arrowup" => "up",
        "arrowdown" => "down",
        "return" | "enter" | "tab" | "space" | "backspace" | "delete" | "escape" | "left"
        | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "insert" => &lower,
        name if name
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=12).contains(&number)) =>
        {
            &lower
        }
        _ if key.chars().count() == 1 => key,
        _ => return Err(format!("Unknown key '{key}'.")),
    };
    // Ctrl+T and ctrl+t are the same shortcut; Shift is named on its own.
    let key = if modifiers.is_empty() {
        key.to_owned()
    } else {
        key.to_ascii_lowercase()
    };
    Ok((key, modifiers))
}

async fn press_key(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let keys = text(params, "key")?;
    let (key, modifiers) = shortcut(keys)?;
    let mut request = whole_screen();
    // A shifted character on its own ("P", "!") is text: the driver presses its key without Shift.
    let typed = modifiers.is_empty()
        && key.chars().count() == 1
        && !key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let tool = if typed {
        request["text"] = json!(key);
        "type_text"
    } else {
        request["key"] = json!(key);
        request["modifiers"] = json!(modifiers);
        "press_key"
    };
    let effect = act(driver, tool, request).await?;
    Ok(json!({ "pressed": keys, "effect": effect }))
}

/// A distance in pixels as a direction and 1 to 50 wheel steps. Negative goes down or right, as on macOS.
fn wheel(distance: f64, negative: &'static str, positive: &'static str) -> (&'static str, u64) {
    let direction = if distance < 0.0 { negative } else { positive };
    (
        direction,
        (distance.abs() / STEP).round().clamp(1.0, 50.0) as u64,
    )
}

async fn scroll(driver: &mut Connection, params: &Value) -> Result<Value, Refusal> {
    let distance = |key: &str, default: f64| match params.get(key) {
        None => Ok(default),
        Some(value) => value
            .as_f64()
            .ok_or_else(|| "Invalid scroll distance.".to_owned()),
    };
    let (dx, dy) = (distance("dx", 0.0)?, distance("dy", -300.0)?);
    if dx == 0.0 && dy == 0.0 {
        return Err("Scroll distance must be nonzero.".into());
    }
    let mut request = whole_screen();
    point(params, &mut request)?;
    let mut effect = "confirmed";
    for (distance, negative, positive) in [(dy, "down", "up"), (dx, "right", "left")] {
        if distance == 0.0 {
            continue;
        }
        let (direction, amount) = wheel(distance, negative, positive);
        request["direction"] = json!(direction);
        request["amount"] = json!(amount);
        if act(driver, "scroll", request.clone()).await? != "confirmed" {
            effect = "unconfirmed";
        }
    }
    Ok(json!({ "scrolled": true, "dx": dx, "dy": dy, "effect": effect }))
}

#[cfg(test)]
#[path = "adapter_tests.rs"]
mod tests;
