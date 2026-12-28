//! Which desktop route this system has, and how a tool reaches it.
use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use std::process::Command;

#[cfg(not(target_os = "macos"))]
use super::{adapter, display, driver};

pub fn route(isolated: bool) -> &'static str {
    if cfg!(target_os = "macos") {
        "macos-native"
    } else if cfg!(windows) {
        "windows-uia"
    } else if isolated {
        "linux-agent-display"
    } else {
        "linux-desktop"
    }
}

/// The desktop session, for telemetry and the advice in errors.
pub fn desktop(isolated: bool) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        let _ = isolated;
        "macos"
    }
    #[cfg(not(target_os = "macos"))]
    if isolated { "x11" } else { display::desktop() }
}

/// The desktop a command works on. On Windows and Linux it keeps the driver running between calls.
pub struct Desktop {
    #[cfg(not(target_os = "macos"))]
    root: Option<String>,
    pub isolated: bool,
    #[cfg(not(target_os = "macos"))]
    driver: Option<driver::Driver>,
}

impl Desktop {
    #[cfg(target_os = "macos")]
    pub fn new(_root: Option<&str>, isolated: bool) -> Self {
        Self { isolated }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn new(root: Option<&str>, isolated: bool) -> Self {
        Self {
            root: root.map(str::to_owned),
            isolated,
            driver: None,
        }
    }

    #[cfg(target_os = "macos")]
    pub async fn execute(&mut self, tool: &str, params: &Value) -> Result<Value, String> {
        if self.isolated {
            return Err("The isolated display is Linux only.".into());
        }
        super::macos::execute_tool(tool, params).await
    }

    #[cfg(not(target_os = "macos"))]
    pub async fn execute(&mut self, tool: &str, params: &Value) -> Result<Value, String> {
        let running = self
            .driver
            .take()
            .and_then(|mut driver| driver.running().then_some(driver));
        let mut driver = match running {
            Some(driver) => driver,
            None => driver::Driver::installed(self.root.as_deref(), self.isolated).await?,
        };
        let desktop = desktop(self.isolated);
        let result = adapter::execute(&mut driver.connection, tool, params, desktop).await;
        self.driver = Some(driver);
        let mut result = result?;
        result["route"] = json!(route(self.isolated));
        Ok(result)
    }

    /// Checks what the desktop tools need, without asking the person for anything.
    pub async fn permissions(&mut self) -> Value {
        #[cfg(target_os = "macos")]
        {
            // Skip spawning osascript in unit tests to avoid live TCC probes and subprocess overhead.
            let ax_ok = !cfg!(test)
                && Command::new("osascript")
                    .args([
                        "-l",
                        "JavaScript",
                        "-e",
                        "try { Application('System Events').processes.name(); 'ok'; } catch (e) { 'denied'; }",
                    ])
                    .output()
                    .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "ok");
            json!({
                "os": "macos",
                "route": route(false),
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
            let error = self.execute("list_windows", &json!({})).await.err();
            let desktop = desktop(self.isolated);
            let guidance = match (&error, desktop) {
                (Some(error), _) => error.as_str(),
                (None, "gnome") => {
                    "GNOME asks to allow Remote Interaction the first time Bay clicks or types. Run `bay computer setup --desktop-helper` once if windows are missing."
                }
                (None, "kde") => {
                    "KDE support is experimental. Run `bay computer setup --desktop-helper` once to capture windows."
                }
                (None, "sway" | "other") => {
                    "Bay can read, click and scroll here. Typing needs an `element` from accessibility_tree."
                }
                (None, "windows") => "Ready. Apps that run as administrator can’t be controlled.",
                (None, _) => "Ready.",
            };
            json!({
                "os": std::env::consts::OS,
                "route": route(self.isolated),
                "desktop": desktop,
                "ready": error.is_none(),
                "guidance": guidance,
            })
        }
    }

    pub async fn doctor(&mut self) -> Value {
        let permissions = self.permissions().await;
        #[cfg(target_os = "macos")]
        let (checks, ok) = {
            let osa = which_exists("osascript");
            let capture = which_exists("screencapture");
            (
                json!({ "osascript": osa, "screencapture": capture }),
                osa && capture && permissions["accessibility"] == true,
            )
        };
        #[cfg(not(target_os = "macos"))]
        let (checks, ok) = (
            json!({
                "driver": driver::VERSION,
                "installed": driver::installed(self.root.as_deref()),
            }),
            permissions["ready"] == true,
        );
        json!({
            "os": std::env::consts::OS,
            "route": route(self.isolated),
            "permissions": permissions,
            "checks": checks,
            "ok": ok,
        })
    }
}

/// `bay computer setup`.
pub async fn setup(
    root: Option<&str>,
    bundle: Option<&str>,
    expected_sha256: Option<&str>,
    desktop_helper: bool,
) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        let _ = (root, bundle, expected_sha256, desktop_helper);
        Ok(json!({ "message": "nothing to install" }))
    }
    #[cfg(not(target_os = "macos"))]
    if desktop_helper {
        driver::install_desktop_helper(root).await
    } else {
        driver::install(root, bundle, expected_sha256).await
    }
}

/// `bay computer display`: an exit code, and what to print.
pub async fn display(
    root: Option<&str>,
    action: &str,
    command: &[String],
) -> Result<(i32, Option<Value>), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = (root, action, command);
        Err("The isolated display is Linux only.".into())
    }
    #[cfg(not(target_os = "macos"))]
    if action == "run" {
        Ok((display::run(root, command).await?, None))
    } else {
        Ok((0, Some(display::manage(root, action).await?)))
    }
}

#[cfg_attr(windows, allow(dead_code))]
pub(super) fn which_exists(program: &str) -> bool {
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

    #[tokio::test]
    async fn doctor_returns_a_structured_report() {
        // An empty folder has no driver, so nothing starts on any system.
        let root = tempfile::tempdir().unwrap();
        let report = Desktop::new(root.path().to_str(), false).doctor().await;
        assert_eq!(report["route"], route(false));
        assert_eq!(report["ok"], false);
        assert!(report["permissions"]["guidance"].is_string());
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn every_tool_asks_for_setup_first() {
        let root = tempfile::tempdir().unwrap();
        let mut desktop = Desktop::new(root.path().to_str(), false);
        for tool in super::super::COMPUTER_TOOLS {
            let error = desktop.execute(tool.name, &json!({})).await.unwrap_err();
            assert_eq!(error, driver::NOT_INSTALLED);
        }
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn the_isolated_display_is_refused() {
        let error = Desktop::new(None, true)
            .execute("list_apps", &json!({}))
            .await;
        assert!(error.unwrap_err().contains("Linux"));
    }
}
