//! Which desktop this is, and the isolated display on Linux: Xvfb with a small window manager, run by the user's systemd.
use std::path::PathBuf;

use serde_json::{Value, json};
use tokio::process::Command;

use super::driver;

const UNIT: &str = "bay-agent-display.service";

/// The desktop the driver talks to, as one of the words `computer_action` accepts.
pub fn desktop() -> &'static str {
    if cfg!(windows) {
        return "windows";
    }
    let var = |name| std::env::var(name).unwrap_or_default();
    desktop_from(&var("XDG_CURRENT_DESKTOP"), &var("WAYLAND_DISPLAY"))
}

fn desktop_from(current: &str, wayland: &str) -> &'static str {
    if wayland.is_empty() {
        return "x11";
    }
    let current = current.to_ascii_lowercase();
    ["gnome", "kde", "sway"]
        .into_iter()
        .find(|name| current.split(':').any(|part| part == *name))
        .unwrap_or("other")
}

/// The isolated display's X11 number, its own D-Bus session and the file that lets clients in.
pub struct Screen {
    number: String,
    bus: String,
    authority: PathBuf,
}

impl Screen {
    /// Points a command at this display and away from the person's own desktop.
    pub fn apply(&self, command: &mut Command) {
        command
            .env("DISPLAY", &self.number)
            // Apps that D-Bus starts, and the accessibility service, belong to a session: this display has its own.
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .env_remove("AT_SPI_BUS_ADDRESS")
            .env("XAUTHORITY", &self.authority)
            .env("XDG_SESSION_TYPE", "x11")
            .env("GDK_BACKEND", "x11")
            .env("QT_QPA_PLATFORM", "xcb")
            .env_remove("WAYLAND_DISPLAY");
    }
}

const OFF: &str = "The isolated display is off. Run `bay computer display on` first.";

/// The running isolated display.
pub fn current(root: Option<&str>) -> Result<Screen, String> {
    if !cfg!(target_os = "linux") {
        return Err("The isolated display is Linux only.".into());
    }
    let active = std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", UNIT])
        .status()
        .is_ok_and(|status| status.success());
    let folder = driver::folder(root);
    let saved = std::fs::read_to_string(folder.join("display")).unwrap_or_default();
    match saved.split_once('\n') {
        Some((number, bus)) if active => Ok(Screen {
            number: number.to_owned(),
            bus: bus.to_owned(),
            authority: folder.join("display.auth"),
        }),
        _ => Err(OFF.into()),
    }
}

async fn on(root: Option<&str>) -> Result<Value, String> {
    if let Ok(screen) = current(root) {
        return Ok(json!({ "display": screen.number, "on": true }));
    }
    if let Some(missing) = ["xvfb-run", "openbox", "dbus-run-session", "systemd-run"]
        .into_iter()
        .find(|program| !super::platform::which_exists(program))
    {
        return Err(format!(
            "The isolated display needs {missing}. Install xvfb and openbox with your package manager."
        ));
    }
    let folder = driver::folder(root);
    let failed = |err: std::io::Error| format!("Couldn’t start the isolated display: {err}");
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let details = folder.join("display");
    match std::fs::remove_file(&details) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(failed(err)),
        _ => {}
    }
    let result = Command::new("systemd-run")
        .args(["--user", "--collect", "--quiet", "--unit", UNIT])
        .args(["xvfb-run", "--auto-servernum", "--auth-file"])
        .arg(folder.join("display.auth"))
        .args(["--server-args", "-screen 0 1280x800x24 -nolisten tcp"])
        // openbox answers the window queries the driver makes. The details are written once the display is up.
        .args([
            "dbus-run-session",
            "sh",
            "-c",
            r#"printf '%s\n%s' "$DISPLAY" "$DBUS_SESSION_BUS_ADDRESS" >"$0.new" && mv "$0.new" "$0" && exec openbox"#,
        ])
        .arg(&details)
        .output()
        .await
        .map_err(failed)?;
    if !result.status.success() {
        return Err(format!(
            "Couldn’t start the isolated display: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    for _ in 0..100 {
        if let Ok(screen) = current(root) {
            return Ok(json!({ "display": screen.number, "on": true }));
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(format!(
        "The isolated display didn’t start. See `journalctl --user -u {UNIT}`."
    ))
}

async fn off(root: Option<&str>) -> Result<Value, String> {
    if current(root).is_ok() {
        let result = Command::new("systemctl")
            .args(["--user", "stop", UNIT])
            .output()
            .await
            .map_err(|err| format!("Couldn’t stop the isolated display: {err}"))?;
        if !result.status.success() {
            return Err(format!(
                "Couldn’t stop the isolated display: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
    }
    Ok(json!({ "on": false }))
}

/// `bay computer display on|off|status`.
pub async fn manage(root: Option<&str>, action: &str) -> Result<Value, String> {
    if !cfg!(target_os = "linux") {
        return Err("The isolated display is Linux only.".into());
    }
    match action {
        "on" => on(root).await,
        "off" => off(root).await,
        "status" => Ok(match current(root) {
            Ok(screen) => json!({ "on": true, "display": screen.number }),
            Err(_) => json!({ "on": false }),
        }),
        other => Err(format!(
            "unknown display action '{other}' (use on, off, status or run)"
        )),
    }
}

/// `bay computer display run <command>`: runs it on the isolated display and returns its exit code.
pub async fn run(root: Option<&str>, command: &[String]) -> Result<i32, String> {
    let (program, args) = command
        .split_first()
        .ok_or("display run needs a command to run")?;
    let screen = current(root)?;
    let mut command = Command::new(program);
    command.args(args);
    screen.apply(&mut command);
    let status = command
        .status()
        .await
        .map_err(|err| format!("Couldn’t run {program}: {err}"))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_comes_from_the_session() {
        assert_eq!(desktop_from("ubuntu:GNOME", "wayland-0"), "gnome");
        assert_eq!(desktop_from("KDE", "wayland-0"), "kde");
        assert_eq!(desktop_from("Hyprland", "wayland-1"), "other");
        // GNOME on X11 works like any other X11 desktop.
        assert_eq!(desktop_from("GNOME", ""), "x11");
    }

    #[test]
    fn a_command_on_the_isolated_display_cannot_reach_the_real_one() {
        let screen = Screen {
            number: ":99".into(),
            bus: "unix:abstract=agent".into(),
            authority: "display.auth".into(),
        };
        let mut command = Command::new("app");
        screen.apply(&mut command);
        let set: Vec<_> = command.as_std().get_envs().collect();
        assert!(set.contains(&("DISPLAY".as_ref(), Some(":99".as_ref()))));
        assert!(set.contains(&("WAYLAND_DISPLAY".as_ref(), None)));
        let bus = "unix:abstract=agent";
        assert!(set.contains(&("DBUS_SESSION_BUS_ADDRESS".as_ref(), Some(bus.as_ref()))));
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn other_systems_have_no_isolated_display() {
        for action in ["on", "off", "status"] {
            assert!(manage(None, action).await.unwrap_err().contains("Linux"));
        }
        assert!(run(None, &["app".into()]).await.is_err());
    }
}
