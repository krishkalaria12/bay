//! Native desktop capabilities. Unsupported platforms never launch a child or post input.
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use std::process::Command;

pub fn route() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos-native"
    } else {
        "unsupported"
    }
}

pub fn supported() -> bool {
    cfg!(target_os = "macos")
}

pub async fn execute_tool(tool: &str, params: &Value) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        super::macos::execute_tool(tool, params).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (tool, params);
        Err("Desktop automation is unsupported on this system.".into())
    }
}

/// Checks OS Accessibility & Screen Recording permissions without triggering intrusive prompts.
pub fn check_permissions() -> Value {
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

        json!({
            "os": "macos",
            "route": route(),
            "accessibility": ax_ok,


            "guidance": if ax_ok {
                "Accessibility permission is active."
            } else {
                "Enable Accessibility and Screen Recording in System Settings > Privacy & Security."
            }
        })
    }

    #[cfg(not(target_os = "macos"))]
    {
        json!({"os":std::env::consts::OS,"route":route(),"supported":false})
    }
}

pub fn doctor_report() -> Value {
    let permissions = check_permissions();
    let mut report =
        json!({"os":std::env::consts::OS,"route":route(),"permissions":permissions,"ok":false});
    if supported() {
        let osa = which_exists("osascript");
        let capture = which_exists("screencapture");
        report["checks"] = json!({"osascript":osa,"screencapture":capture});
        report["ok"] = json!(osa && capture && permissions["accessibility"] == true);
    }
    report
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
        let route = route();
        assert!(!route.is_empty());
        let doc = doctor_report();
        assert_eq!(doc["route"], route);
        assert!(doc.get("permissions").is_some());
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn unsupported_tools_are_hidden_and_refused() {
        assert_eq!(super::super::tools_json()["tools"], json!([]));
        for tool in super::super::COMPUTER_TOOLS {
            assert!(
                execute_tool(tool.name, &json!({}))
                    .await
                    .unwrap_err()
                    .contains("unsupported")
            );
        }
    }
}
