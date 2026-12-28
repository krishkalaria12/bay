//! The desktop driver behind `bay computer` on Windows and Linux: Cua Driver (MIT), pinned to one release.
//! `setup` downloads it; every other command starts it as a child and speaks MCP over its stdin and stdout.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::Command;

use crate::browse::short_sha256_hex;
use crate::endpoint::data_root;

use super::display;

/// Changed only by scripts/update-computer-driver.sh, which checks the release's signature first.
pub const VERSION: &str = "0.87.0";
const RELEASES: &str = "https://github.com/trycua/cua/releases/download";
/// The driver's own input limit is about 12 s; a slow accessibility tree can take longer.
const CALL_LIMIT: Duration = Duration::from_secs(45);
const START_LIMIT: Duration = Duration::from_secs(15);
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(600);

/// The driver's tools Bay uses. The policy file keeps every other one shut: clipboard, recording, browser profiles, …
const TOOLS: &[&str] = &[
    "bring_to_front",
    "click",
    "get_desktop_state",
    "get_window_state",
    "launch_app",
    "list_windows",
    "press_key",
    "scroll",
    "type_text",
];

struct Pin {
    archive: &'static str,
    bytes: usize,
    sha256: &'static str,
}

/// The `-cli` archives: the program and its licences, without the SDK libraries.
const PIN: Option<Pin> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(Pin {
        archive: "cua-driver-rs-0.87.0-linux-x86_64-cli.tar.gz",
        bytes: 15_030_486,
        sha256: "cfa4e0088dd8d75933021a1335cbec99a426407a6001dcbfb1a716ba798eab64",
    })
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some(Pin {
        archive: "cua-driver-rs-0.87.0-windows-x86_64-cli.zip",
        bytes: 18_323_680,
        sha256: "3318de3886c23a0724a31b163daf24260e8ccce78384299cb0e58ad6ea4bd03b",
    })
} else {
    None
};

const PROGRAM: &str = if cfg!(windows) {
    "cua-driver.exe"
} else {
    "cua-driver"
};

pub const NOT_INSTALLED: &str =
    "The desktop driver isn’t installed. Run `bay computer setup` first.";

/// `<data>/computer`, with one folder per driver version.
pub fn folder(root: Option<&str>) -> PathBuf {
    data_root(root).join("computer")
}

fn program(root: Option<&str>) -> PathBuf {
    folder(root).join(VERSION).join(PROGRAM)
}

pub fn installed(root: Option<&str>) -> bool {
    program(root).is_file()
}

/// Snap and Flatpak keep Bay away from other apps, so no driver could work there.
pub fn sandbox() -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        None
    } else if std::env::var_os("SNAP").is_some() {
        Some("Snap")
    } else if Path::new("/.flatpak-info").exists() {
        Some("Flatpak")
    } else {
        None
    }
}

fn sandbox_error(kind: &str) -> String {
    format!(
        "The {kind} package can’t reach other apps. Install Bay from a .deb, .rpm, AUR or AppImage package to use `bay computer`."
    )
}

/// Checks `bytes` against a size (when known) and a SHA-256.
fn verify(bytes: &[u8], size: Option<usize>, sha256: &str) -> Result<(), String> {
    if let Some(size) = size
        && bytes.len() != size
    {
        return Err(format!(
            "The driver has the wrong size: {} bytes, not {size}.",
            bytes.len()
        ));
    }
    let actual = short_sha256_hex(bytes, 64);
    if !actual.eq_ignore_ascii_case(sha256.trim()) {
        return Err(format!(
            "The driver’s SHA-256 doesn’t match: expected {}, got {actual}.",
            sha256.trim()
        ));
    }
    Ok(())
}

async fn download(pin: &Pin) -> Result<Vec<u8>, String> {
    let url = format!("{RELEASES}/cua-driver-rs-v{VERSION}/{}", pin.archive);
    let failed = |err: reqwest::Error| format!("Couldn’t download the driver: {err}");
    let mut reply = reqwest::Client::builder()
        .timeout(DOWNLOAD_LIMIT)
        .build()
        .map_err(failed)?
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    let mut bytes = Vec::with_capacity(pin.bytes);
    while let Some(chunk) = reply.chunk().await.map_err(failed)? {
        if bytes.len() + chunk.len() > pin.bytes {
            return Err("The download is larger than the driver should be.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Installs the pinned driver, or the caller's own copy: an archive or a bare program, named with its SHA-256.
pub async fn install(
    root: Option<&str>,
    bundle: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<Value, String> {
    if let Some(kind) = sandbox() {
        return Err(sandbox_error(kind));
    }
    let (name, bytes) = match bundle {
        Some(path) => {
            let bytes =
                std::fs::read(path).map_err(|err| format!("Couldn’t read {path}: {err}"))?;
            let sha256 = expected_sha256
                .or(PIN.as_ref().map(|pin| pin.sha256))
                .ok_or("Pass --expected-sha256 with --bundle on this system.")?;
            verify(&bytes, None, sha256)?;
            (path.to_owned(), bytes)
        }
        None => {
            let pin = PIN
                .as_ref()
                .ok_or("There is no desktop driver for this processor yet.")?;
            let bytes = download(pin).await?;
            verify(&bytes, Some(pin.bytes), pin.sha256)?;
            (pin.archive.to_owned(), bytes)
        }
    };
    let folder = folder(root);
    let failed = |err: std::io::Error| format!("Couldn’t install the driver: {err}");
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let work = tempfile::Builder::new()
        .prefix("setup-")
        .tempdir_in(&folder)
        .map_err(failed)?;
    let fresh = unpack(&name, &bytes, work.path()).await?;
    write_policy(&fresh).map_err(failed)?;
    // A driver that can't start never replaces one that can.
    let mut trial = Driver::start(&fresh, None).await?;
    trial.stop().await;
    replace(&fresh, &folder.join(VERSION), work.path()).map_err(failed)?;
    for entry in std::fs::read_dir(&folder).map_err(failed)?.flatten() {
        let name = entry.file_name();
        let old = name.to_string_lossy();
        if old != VERSION && old.split('.').all(|part| part.parse::<u32>().is_ok()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    Ok(json!({ "installed": VERSION, "path": program(root).to_string_lossy() }))
}

/// Swaps `fresh` into `target`, putting the old folder back when the second step fails.
fn replace(fresh: &Path, target: &Path, work: &Path) -> std::io::Result<()> {
    let old = work.join("old");
    let had_old = target.exists();
    if had_old {
        std::fs::rename(target, &old)?;
    }
    std::fs::rename(fresh, target).inspect_err(|_| {
        if had_old {
            let _ = std::fs::rename(&old, target);
        }
    })
}

/// Unpacks into `work` and returns the folder that holds the program.
async fn unpack(name: &str, bytes: &[u8], work: &Path) -> Result<PathBuf, String> {
    let failed = |err: std::io::Error| format!("Couldn’t unpack the driver: {err}");
    let out = work.join("new");
    std::fs::create_dir(&out).map_err(failed)?;
    if !name.ends_with(".tar.gz") && !name.ends_with(".zip") {
        let target = out.join(PROGRAM);
        std::fs::write(&target, bytes).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                .map_err(failed)?;
        }
        return Ok(out);
    }
    let archive = work.join("archive");
    std::fs::write(&archive, bytes).map_err(failed)?;
    // Windows ships bsdtar, which reads zip files too. Name it in full: Git's own tar may come first on PATH.
    let tar = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32\\tar.exe")
    } else {
        "tar".into()
    };
    let result = Command::new(tar)
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&out)
        .output()
        .await
        .map_err(failed)?;
    if !result.status.success() {
        return Err(format!(
            "Couldn’t unpack the driver: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    // The Windows archive keeps its files one folder down.
    let inner = std::fs::read_dir(&out).map_err(failed)?;
    std::iter::once(out.clone())
        .chain(inner.flatten().map(|entry| entry.path()))
        .find(|folder| folder.join(PROGRAM).is_file())
        .ok_or_else(|| format!("The archive has no {PROGRAM}."))
}

fn write_policy(folder: &Path) -> std::io::Result<()> {
    let mut policy = "allow:\n  tools:\n".to_owned();
    for tool in TOOLS {
        policy.push_str(&format!("    - {tool}\n"));
    }
    std::fs::write(folder.join("bay-policy.yaml"), policy)
}

/// Turns on what the driver needs from GNOME or KDE on Wayland.
pub async fn install_desktop_helper(root: Option<&str>) -> Result<Value, String> {
    if !installed(root) {
        return Err(NOT_INSTALLED.into());
    }
    let folder = folder(root).join(VERSION);
    let (mut command, next) = match display::desktop() {
        "gnome" => (
            Command::new(folder.join("wayland-helper/install.sh")),
            "Sign out and in once. GNOME then asks to allow Remote Interaction the first time Bay clicks or types.",
        ),
        "kde" => {
            let mut command = Command::new(folder.join(PROGRAM));
            command.args(["kwin-capture", "on"]);
            (
                command,
                "Window capture is on. KDE support is experimental.",
            )
        }
        _ => return Err("Only GNOME and KDE on Wayland need a desktop helper.".into()),
    };
    environment(&mut command, &folder, None);
    let result = command
        .output()
        .await
        .map_err(|err| format!("Couldn’t set up the desktop helper: {err}"))?;
    if !result.status.success() {
        return Err(format!(
            "Couldn’t set up the desktop helper: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(json!({ "helper": display::desktop(), "next": next }))
}

/// The driver sends usage data unless told not to, and reads its permission mode from the environment. Bay decides both.
fn environment(command: &mut Command, folder: &Path, screen: Option<&display::Screen>) {
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        // An administrator's policy may only narrow what the driver does, so it stays.
        if text.starts_with("CUA_") && text != "CUA_DRIVER_MANAGED_POLICY_FILE" {
            command.env_remove(&name);
        }
    }
    command
        .env("DO_NOT_TRACK", "1")
        .env("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false")
        .env("CUA_DRIVER_PERMISSION_MODE", "standard")
        .env("CUA_DRIVER_POLICY_FILE", folder.join("bay-policy.yaml"));
    if let Some(screen) = screen {
        screen.apply(command);
    }
}

/// A failed call: the driver's code, when it gave one, and its words.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
}

impl From<String> for Refusal {
    fn from(message: String) -> Self {
        Self {
            code: String::new(),
            message,
        }
    }
}

impl From<&str> for Refusal {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

/// One MCP connection: a line of JSON each way per message.
pub struct Connection {
    lines: Lines<BufReader<Box<dyn AsyncRead + Unpin>>>,
    writer: Box<dyn AsyncWrite + Unpin>,
    next_id: u64,
}

const STOPPED: &str = "The desktop driver stopped.";

impl Connection {
    pub async fn open(
        reader: impl AsyncRead + Unpin + 'static,
        writer: impl AsyncWrite + Unpin + 'static,
    ) -> Result<Self, String> {
        let reader: Box<dyn AsyncRead + Unpin> = Box::new(reader);
        let mut connection = Self {
            lines: BufReader::new(reader).lines(),
            writer: Box::new(writer),
            next_id: 0,
        };
        let hello = json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "bay", "version": crate::version::VERSION }
        });
        connection.request("initialize", hello, START_LIMIT).await?;
        connection
            .send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await?;
        Ok(connection)
    }

    async fn send(&mut self, message: &Value) -> Result<(), String> {
        let line = format!("{message}\n");
        self.writer
            .write_all(line.as_bytes())
            .await
            .map_err(|_| STOPPED)?;
        self.writer.flush().await.map_err(|_| STOPPED.to_owned())
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await?;
        let reply = async {
            loop {
                let Ok(Some(line)) = self.lines.next_line().await else {
                    return Err(STOPPED.to_owned());
                };
                // Notifications and replies to calls that ran out of time are skipped.
                if let Ok(message) = serde_json::from_str::<Value>(&line)
                    && message["id"] == json!(id)
                {
                    return Ok(message);
                }
            }
        };
        let reply = tokio::time::timeout(limit, reply)
            .await
            .map_err(|_| "The desktop driver didn’t answer in time.".to_owned())??;
        if let Some(error) = reply.get("error") {
            return Err(error["message"]
                .as_str()
                .unwrap_or("The desktop driver refused the request.")
                .to_owned());
        }
        Ok(reply["result"].clone())
    }

    /// Calls one driver tool and returns its structured result.
    pub async fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, Refusal> {
        let params = json!({ "name": tool, "arguments": arguments });
        let result = self.request("tools/call", params, CALL_LIMIT).await?;
        let data = &result["structuredContent"];
        let refused = data["status"] == "refused" || data["effect"] == "refused";
        if result["isError"] != true && !refused {
            return Ok(data.clone());
        }
        let text = |value: &Value| value.as_str().map(str::to_owned);
        Err(Refusal {
            code: text(&data["code"])
                .or_else(|| text(&data["refusal"]["code"]))
                .unwrap_or_default(),
            message: text(&result["content"][0]["text"])
                .or_else(|| text(&data["refusal"]["message"]))
                .unwrap_or_else(|| "The desktop driver refused the request.".into()),
        })
    }
}

/// A running driver. It ends with this process: closing its stdin stops it.
pub struct Driver {
    pub connection: Connection,
    child: tokio::process::Child,
}

impl Driver {
    async fn start(folder: &Path, screen: Option<&display::Screen>) -> Result<Self, String> {
        let mut command = Command::new(folder.join(PROGRAM));
        // `--legacy-mcp` lists the single tools; without it the driver only offers its bundled ones.
        command
            .args(["mcp", "--legacy-mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        environment(&mut command, folder, screen);
        let failed = |why: &str| format!("Couldn’t start the desktop driver: {why}");
        let mut child = command.spawn().map_err(|err| failed(&err.to_string()))?;
        let (Some(reader), Some(writer)) = (child.stdout.take(), child.stdin.take()) else {
            return Err(failed("it has no pipes"));
        };
        let connection = Connection::open(reader, writer)
            .await
            .map_err(|err| failed(&err))?;
        Ok(Self { connection, child })
    }

    /// Starts the installed driver, on the isolated display when `isolated`.
    pub async fn installed(root: Option<&str>, isolated: bool) -> Result<Self, String> {
        if let Some(kind) = sandbox() {
            return Err(sandbox_error(kind));
        }
        if !installed(root) {
            return Err(NOT_INSTALLED.into());
        }
        let screen = isolated.then(|| display::current(root)).transpose()?;
        Self::start(&folder(root).join(VERSION), screen.as_ref()).await
    }

    /// Ends the program and waits for it: Windows can't move a folder whose program still runs.
    async fn stop(&mut self) {
        let _ = self.child.kill().await;
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_driver_that_differs_from_its_hash_or_size_is_refused() {
        let sha256 = short_sha256_hex(b"driver", 64);
        assert_eq!(verify(b"driver", Some(6), &sha256.to_uppercase()), Ok(()));
        let size = verify(b"driver", Some(7), &sha256).unwrap_err();
        assert!(size.contains("size"));
        let hash = verify(b"drives", Some(6), &sha256).unwrap_err();
        assert!(hash.contains("SHA-256"));
    }

    #[test]
    fn a_failed_swap_puts_the_old_driver_back() {
        let work = tempfile::tempdir().unwrap();
        let target = work.path().join(VERSION);
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join(PROGRAM), "old").unwrap();
        assert!(replace(&work.path().join("missing"), &target, work.path()).is_err());
        assert_eq!(std::fs::read(target.join(PROGRAM)).unwrap(), b"old");

        let fresh = work.path().join("fresh");
        std::fs::create_dir(&fresh).unwrap();
        std::fs::write(fresh.join(PROGRAM), "new").unwrap();
        replace(&fresh, &target, work.path()).unwrap();
        assert_eq!(std::fs::read(target.join(PROGRAM)).unwrap(), b"new");
    }

    #[tokio::test]
    async fn a_copy_that_cannot_start_leaves_the_installed_driver_alone() {
        let root = tempfile::tempdir().unwrap();
        let root_text = root.path().to_string_lossy().into_owned();
        let kept = program(Some(&root_text));
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::fs::write(&kept, "working").unwrap();
        let bundle = root.path().join("broken");
        std::fs::write(&bundle, "not a program").unwrap();
        let sha256 = short_sha256_hex(b"not a program", 64);
        let result = install(Some(&root_text), bundle.to_str(), Some(&sha256)).await;
        assert!(result.unwrap_err().contains("start"));
        assert_eq!(std::fs::read(&kept).unwrap(), b"working");
        // Only the version folder is left: the work folder is gone.
        let left = std::fs::read_dir(folder(Some(&root_text))).unwrap();
        assert_eq!(left.count(), 1);
    }

    #[test]
    fn the_child_gets_bays_settings() {
        let mut command = Command::new("driver");
        environment(&mut command, Path::new("driver"), None);
        let value = |name: &str| {
            let mut set = command.as_std().get_envs();
            let (_, value) = set.find(|(key, _)| *key == name).unwrap();
            value.unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(value("DO_NOT_TRACK"), "1");
        assert_eq!(value("CUA_DRIVER_RS_TELEMETRY_ENABLED"), "false");
        assert_eq!(value("CUA_DRIVER_PERMISSION_MODE"), "standard");
        assert!(value("CUA_DRIVER_POLICY_FILE").ends_with("bay-policy.yaml"));
    }
}
