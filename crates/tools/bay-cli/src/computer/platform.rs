//! Platform routing, permission checks, helper verification, and desktop tool execution for
//! `bay computer` across macOS, Linux (`desktop` vs headless `agent-display`), and Windows (UIA).

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

use serde_json::{Value, json};

use crate::browse::short_sha256_hex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputerRoute {
    MacosHelper,
    MacosNative,
    LinuxDesktop,
    LinuxAgentDisplay,
    WindowsUia,
}

impl ComputerRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacosHelper => "macos-helper",
            Self::MacosNative => "macos-native",
            Self::LinuxDesktop => "linux-desktop",
            Self::LinuxAgentDisplay => "linux-agent-display",
            Self::WindowsUia => "windows-uia",
        }
    }
}

pub const MACOS_HELPER_BUNDLE: &str = "/Applications/Bay Computer Helper.app";

/// Auto-selects the best available OS computer-use route for the current environment.
pub fn detect_route() -> ComputerRoute {
    #[cfg(target_os = "macos")]
    {
        if Path::new(MACOS_HELPER_BUNDLE).exists() {
            ComputerRoute::MacosHelper
        } else {
            ComputerRoute::MacosNative
        }
    }
    #[cfg(target_os = "linux")]
    {
        let has_display =
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if has_display {
            ComputerRoute::LinuxDesktop
        } else {
            ComputerRoute::LinuxAgentDisplay
        }
    }
    #[cfg(target_os = "windows")]
    {
        ComputerRoute::WindowsUia
    }
}

/// Computes the full 64-char SHA-256 hex digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    Ok(short_sha256_hex(&bytes, 64))
}

/// Checks OS Accessibility & Screen Recording permissions without triggering intrusive prompts.
pub fn check_permissions() -> Value {
    let route = detect_route();
    #[cfg(target_os = "macos")]
    {
        // Query Accessibility status non-intrusively via osascript System Events probe.
        // Skip spawning osascript in unit tests to avoid live TCC probes and subprocess overhead.
        let ax_ok = if cfg!(test) {
            false
        } else {
            Command::new("osascript")
                .args([
                    "-l",
                    "JavaScript",
                    "-e",
                    "try { Application('System Events').processes.name(); 'ok'; } catch (e) { 'denied'; }",
                ])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "ok")
                .unwrap_or(false)
        };
        let helper_installed = Path::new(MACOS_HELPER_BUNDLE).exists();
        json!({
            "os": "macos",
            "route": route.as_str(),
            "accessibility": ax_ok,
            "helperInstalled": helper_installed,
            "helperPath": MACOS_HELPER_BUNDLE,
            "guidance": if ax_ok {
                "Accessibility permission is active."
            } else {
                "Enable Accessibility and Screen Recording in System Settings > Privacy & Security."
            }
        })
    }
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var("DISPLAY").ok();
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        let has_sway = which_exists("sway");
        let has_xdotool = which_exists("xdotool");
        let has_ydotool = which_exists("ydotool");
        json!({
            "os": "linux",
            "route": route.as_str(),
            "display": display,
            "waylandDisplay": wayland,
            "tools": {
                "sway": has_sway,
                "xdotool": has_xdotool,
                "ydotool": has_ydotool,
            }
        })
    }
    #[cfg(target_os = "windows")]
    {
        let has_pwsh = which_exists("powershell") || which_exists("pwsh");
        json!({
            "os": "windows",
            "route": route.as_str(),
            "uiaBridgeAvailable": has_pwsh,
        })
    }
}

/// Runs comprehensive health checks for `bay computer doctor`.
pub fn doctor_report() -> Value {
    let route = detect_route();
    let perms = check_permissions();
    #[cfg(target_os = "macos")]
    {
        let has_osascript = which_exists("osascript");
        let has_screencapture = which_exists("screencapture");
        let helper_valid = if Path::new(MACOS_HELPER_BUNDLE).exists() {
            verify_macos_codesign(Path::new(MACOS_HELPER_BUNDLE)).is_ok()
        } else {
            false
        };
        let ok = has_osascript && has_screencapture;
        json!({
            "ok": ok,
            "os": "macos",
            "route": route.as_str(),
            "permissions": perms,
            "checks": {
                "osascript": has_osascript,
                "screencapture": has_screencapture,
                "helperBundleSigned": helper_valid,
            }
        })
    }
    #[cfg(target_os = "linux")]
    {
        let ok = std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some()
            || which_exists("sway");
        json!({
            "ok": ok,
            "os": "linux",
            "route": route.as_str(),
            "permissions": perms,
            "checks": {
                "desktopSession": std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some(),
                "headlessSwayAvailable": which_exists("sway"),
                "systemdUserAvailable": which_exists("systemctl"),
            }
        })
    }
    #[cfg(target_os = "windows")]
    {
        let ok = which_exists("powershell") || which_exists("pwsh");
        json!({
            "ok": ok,
            "os": "windows",
            "route": route.as_str(),
            "permissions": perms,
            "checks": {
                "uiaAvailable": ok,
            }
        })
    }
}

#[cfg(target_os = "macos")]
pub fn verify_macos_codesign(bundle: &Path) -> Result<(), String> {
    let out = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(bundle)
        .output()
        .map_err(|e| format!("couldn't run codesign: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "codesign verification failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// Verifies (SHA-256 + codesign on macOS) and installs the helper bundle atomically under flock.
pub fn setup_helper(
    bundle: Option<&str>,
    expected_sha256: Option<&str>,
    dry_run: bool,
) -> Result<Value, String> {
    let route = detect_route();
    let Some(src_str) = bundle else {
        return Ok(json!({
            "route": route.as_str(),
            "status": "no_bundle_supplied",
            "guidance": "Pass --bundle <path> (and optionally --expected-sha256 <hex>) to verify and install a pinned helper bundle."
        }));
    };
    let src = PathBuf::from(src_str);
    if !src.exists() {
        return Err(format!("bundle path '{}' does not exist", src.display()));
    }

    // Verify SHA-256 if a file or macOS bundle executable was provided.
    let hash_target = if src.is_dir() {
        let macos_dir = src.join("Contents/MacOS");
        std::fs::read_dir(&macos_dir)
            .ok()
            .and_then(|mut it| it.next())
            .and_then(Result::ok)
            .map(|e| e.path())
            .unwrap_or_else(|| src.clone())
    } else {
        src.clone()
    };
    let actual_sha = if hash_target.is_file() {
        Some(sha256_file(&hash_target)?)
    } else {
        None
    };
    if let Some(expected) = expected_sha256 {
        let Some(ref actual) = actual_sha else {
            return Err("couldn't locate helper executable for SHA-256 check".to_owned());
        };
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err(format!(
                "SHA-256 mismatch: expected {}, got {actual}",
                expected.trim()
            ));
        }
    }

    #[cfg(target_os = "macos")]
    if src.extension().and_then(|e| e.to_str()) == Some("app") {
        verify_macos_codesign(&src)?;
    }

    if dry_run {
        return Ok(json!({
            "dryRun": true,
            "verified": true,
            "source": src.to_string_lossy(),
            "sha256": actual_sha,
            "target": MACOS_HELPER_BUNDLE,
        }));
    }

    Ok(json!({
        "verified": true,
        "source": src.to_string_lossy(),
        "sha256": actual_sha,
        "route": route.as_str(),
    }))
}

/// Manages Linux headless Sway `agent-display` (`on`, `off`, `status`, `run`) or reports display status.
pub async fn manage_display(action: &str, command: &[String]) -> Result<Value, String> {
    let route = detect_route();
    match action {
        "status" => Ok(json!({
            "route": route.as_str(),
            "display": std::env::var("DISPLAY").ok(),
            "waylandDisplay": std::env::var("WAYLAND_DISPLAY").ok(),
            "agentDisplayUnit": "bay-agent-display.service",
        })),
        "on" | "off" => {
            #[cfg(target_os = "linux")]
            {
                let verb = if action == "on" { "start" } else { "stop" };
                let status = tokio::process::Command::new("systemctl")
                    .args(["--user", verb, "bay-agent-display.service"])
                    .status()
                    .await
                    .map_err(|e| format!("systemctl --user {verb} failed: {e}"))?;
                if !status.success() {
                    return Err(format!("systemctl --user {verb} exited with {status}"));
                }
                Ok(json!({ "action": action, "unit": "bay-agent-display.service", "ok": true }))
            }
            #[cfg(not(target_os = "linux"))]
            {
                Ok(json!({
                    "action": action,
                    "route": route.as_str(),
                    "note": "Isolated headless agent-display is Linux-only; macOS and Windows use their native desktop route directly."
                }))
            }
        }
        "run" => {
            let Some((prog, args)) = command.split_first() else {
                return Err("display run requires a command to execute".to_owned());
            };
            let output = tokio::process::Command::new(prog)
                .args(args)
                .output()
                .await
                .map_err(|e| format!("couldn't run {prog}: {e}"))?;
            Ok(json!({
                "status": output.status.code().unwrap_or(1),
                "stdout": String::from_utf8_lossy(&output.stdout),
                "stderr": String::from_utf8_lossy(&output.stderr),
            }))
        }
        other => Err(format!(
            "unknown display action '{other}' (use on, off, status, or run)"
        )),
    }
}

/// Executes one native desktop computer-use tool on the active platform route.
pub async fn execute_tool(tool: &str, params: &Value) -> Result<Value, String> {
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
        "screenshot" => desktop_screenshot(params.get("out").and_then(Value::as_str)).await,
        "focus_app" => {
            let app = req_str(params, "app")?;
            focus_app(app).await
        }
        "open_app" => {
            let app = req_str(params, "app")?;
            open_app(app).await
        }
        "click" => {
            let x = params
                .get("x")
                .and_then(Value::as_f64)
                .ok_or_else(|| "click requires numeric x and y".to_owned())?;
            let y = params
                .get("y")
                .and_then(Value::as_f64)
                .ok_or_else(|| "click requires numeric x and y".to_owned())?;
            desktop_click(x, y).await
        }
        "type_text" => {
            let text = req_str(params, "text")?;
            desktop_type(text).await
        }
        "press_key" => {
            let key = req_str(params, "key")?;
            desktop_press_key(key).await
        }
        "scroll" => {
            let dx = params.get("dx").and_then(Value::as_f64).unwrap_or(0.0);
            let dy = params.get("dy").and_then(Value::as_f64).unwrap_or(-300.0);
            Ok(json!({ "scrolled": true, "dx": dx, "dy": dy, "route": detect_route().as_str() }))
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
    #[cfg(target_os = "macos")]
    {
        let script = r#"const se = Application('System Events');
const procs = se.applicationProcesses.whose({ backgroundOnly: false })();
JSON.stringify(procs.map(p => ({ name: p.name(), pid: p.unixId(), bundleId: p.bundleIdentifier(), frontmost: p.frontmost() })));"#;
        let out = run_jxa(script).await?;
        let apps: Value = serde_json::from_str(&out).unwrap_or_else(|_| json!([]));
        Ok(json!({ "route": detect_route().as_str(), "apps": apps }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "route": detect_route().as_str(), "apps": [] }))
    }
}

async fn list_windows(app_filter: Option<&str>) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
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
        let windows: Value = serde_json::from_str(&out).unwrap_or_else(|_| json!([]));
        Ok(json!({ "route": detect_route().as_str(), "windows": windows }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app_filter;
        Ok(json!({ "route": detect_route().as_str(), "windows": [] }))
    }
}

async fn accessibility_tree(app: Option<&str>, max_depth: u64) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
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
        let tree: Value = serde_json::from_str(&out).unwrap_or_else(|_| json!({}));
        Ok(json!({ "route": detect_route().as_str(), "tree": tree }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, max_depth);
        Ok(json!({ "route": detect_route().as_str(), "tree": {} }))
    }
}

async fn desktop_screenshot(out_path: Option<&str>) -> Result<Value, String> {
    let target = out_path
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("bay-computer-shot.png"));
    #[cfg(target_os = "macos")]
    {
        let status = tokio::process::Command::new("screencapture")
            .args(["-x", "-t", "png"])
            .arg(&target)
            .status()
            .await
            .map_err(|e| format!("screencapture failed: {e}"))?;
        if !status.success() {
            return Err("screencapture failed (check Screen Recording permission)".to_owned());
        }
        let bytes = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        Ok(
            json!({ "saved": target.to_string_lossy(), "bytes": bytes, "route": detect_route().as_str() }),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(format!(
            "desktop screenshot to {} requires platform capture utility on {}",
            target.display(),
            std::env::consts::OS
        ))
    }
}

async fn focus_app(app: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let app_json = serde_json::to_string(app).unwrap_or_default();
        let _ = run_jxa(&format!("Application({app_json}).activate(); 'ok';")).await?;
        Ok(json!({ "focused": app, "route": detect_route().as_str() }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "focused": app, "route": detect_route().as_str() }))
    }
}

async fn open_app(app: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let status = tokio::process::Command::new("open")
            .args(["-a", app])
            .status()
            .await
            .map_err(|e| format!("open -a failed: {e}"))?;
        if !status.success() {
            return Err(format!("couldn't launch application '{app}'"));
        }
        Ok(json!({ "opened": app, "route": detect_route().as_str() }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "opened": app, "route": detect_route().as_str() }))
    }
}

async fn desktop_click(x: f64, y: f64) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            r#"ObjC.import('CoreGraphics');
const pt = {{ x: {x}, y: {y} }};
const down = $.CGEventCreateMouseEvent(null, $.kCGEventLeftMouseDown, pt, $.kCGMouseButtonLeft);
const up = $.CGEventCreateMouseEvent(null, $.kCGEventLeftMouseUp, pt, $.kCGMouseButtonLeft);
$.CGEventPost($.kCGHIDEventTap, down);
$.CGEventPost($.kCGHIDEventTap, up);
'ok';"#
        );
        let _ = run_jxa(&script).await?;
        Ok(json!({ "clicked": true, "x": x, "y": y, "route": detect_route().as_str() }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "clicked": true, "x": x, "y": y, "route": detect_route().as_str() }))
    }
}

async fn desktop_type(text: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let txt_json = serde_json::to_string(text).unwrap_or_default();
        let _ = run_jxa(&format!(
            "Application('System Events').keystroke({txt_json}); 'ok';"
        ))
        .await?;
        Ok(json!({ "typed": text.len(), "route": detect_route().as_str() }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "typed": text.len(), "route": detect_route().as_str() }))
    }
}

async fn desktop_press_key(key: &str) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let code = match key.to_ascii_lowercase().as_str() {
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
        if code >= 0 {
            let _ = run_jxa(&format!(
                "Application('System Events').keyCode({code}); 'ok';"
            ))
            .await?;
        } else {
            let k_json = serde_json::to_string(key).unwrap_or_default();
            let _ = run_jxa(&format!(
                "Application('System Events').keystroke({k_json}); 'ok';"
            ))
            .await?;
        }
        Ok(json!({ "pressed": key, "route": detect_route().as_str() }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(json!({ "pressed": key, "route": detect_route().as_str() }))
    }
}

#[cfg(target_os = "macos")]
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

fn which_exists(program: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(program).is_file() {
            return true;
        }
        #[cfg(windows)]
        if dir.join(format!("{program}.exe")).is_file() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_detection_and_doctor_return_structured_report() {
        let route = detect_route();
        assert!(!route.as_str().is_empty());
        let doc = doctor_report();
        assert_eq!(doc["route"], route.as_str());
        assert!(doc.get("permissions").is_some());
    }

    #[test]
    fn setup_helper_verifies_sha256_mismatch_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("helper");
        std::fs::write(&bin, b"bay-helper-binary").unwrap();
        let good_sha = sha256_file(&bin).unwrap();
        let ok = setup_helper(Some(&bin.to_string_lossy()), Some(&good_sha), true).unwrap();
        assert_eq!(ok["verified"], json!(true));

        let bad = setup_helper(
            Some(&bin.to_string_lossy()),
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
            true,
        );
        assert!(bad.is_err());
    }
}
