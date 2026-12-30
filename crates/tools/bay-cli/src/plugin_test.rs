//! Scratch runs use the desktop JS bridge. Only the parent may touch its throwaway
//! profile. Even an approved plugin cannot reach desktop resources from this CLI.
use bay_plugins::{
    capabilities::{CapabilityKind as Kind, ClipboardAccess, Scope},
    disk::Disk,
    manifest::Manifest,
};
use bay_script_engine::scratch::{MAX_REPLY, MAX_SOURCE, Report};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
#[cfg(not(windows))]
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
#[cfg(not(windows))]
use tokio::process::Command;

pub const HOST: &str = "--internal-plugin-test-host";

struct Profile<'a> {
    manifest: &'a Manifest,
    picker: Option<String>,
    activated: bool,
    disk: Disk,
    clipboard: Option<String>,
    secrets: BTreeMap<String, String>,
}

impl Profile<'_> {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err("Invalid resource request".to_owned());
        }
        let name = args["name"].as_str().unwrap_or_default();
        let grants = || self.manifest.capabilities.iter().flatten();
        let clipboard = |want| {
            self.activated
                && grants().any(|g| {
                    g.kind == Kind::Clipboard
                        && matches!(&g.scope, Scope::Clipboard { access } if *access == want)
                })
        };
        match method {
            "clipboard.read" if clipboard(ClipboardAccess::Read) => Ok(json!(self.clipboard)),
            "clipboard.write" if clipboard(ClipboardAccess::Write) => {
                let text = args["text"]
                    .as_str()
                    .filter(|s| s.len() <= 64 * 1024)
                    .ok_or("Invalid clipboard text")?;
                self.clipboard = Some(text.to_owned());
                Ok(Value::Bool(true))
            }
            "secrets.get" | "secrets.set" | "secrets.delete"
                if grants().any(|g| {
                    g.kind == Kind::Secrets
                        && matches!(&g.scope, Scope::Named { name: key } if key == name)
                }) =>
            {
                if method == "secrets.get" {
                    return Ok(json!(self.secrets.get(name)));
                }
                if method == "secrets.set" {
                    let value = args["value"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 4096)
                        .ok_or("Invalid secret")?;
                    self.secrets.insert(name.to_owned(), value.to_owned());
                } else {
                    self.secrets.remove(name);
                }
                Ok(Value::Bool(true))
            }
            "files.pick"
                if self.activated
                    && self.picker.is_none()
                    && !matches!(name, "private" | "profile" | "") =>
            {
                if !grants().any(|g| {
                    g.kind == Kind::Files
                        && matches!(&g.scope, Scope::Root { name: key, .. } if key == name)
                }) {
                    return Err("Folder not granted".to_owned());
                }
                self.picker = Some(name.to_owned());
                Ok(Value::Bool(true))
            }
            m if m.starts_with("files.") || m.starts_with("storage.") => {
                self.disk.call(self.manifest, method, args)
            }
            _ => Err("Not granted or unavailable in scratch mode".to_owned()),
        }
    }
}

/// Read the adjacent map from the same checked package. Never load the URL in
/// sourceMappingURL or resolve source paths against the local filesystem.
fn original_position(
    folder: &Path,
    package: &bay_plugins::files::Package,
    line: u32,
    column: u32,
) -> Option<String> {
    let path = format!("{}.map", package.manifest.main.as_deref()?);
    let maps = bay_plugins::files::checked_assets(folder, package, &[path.clone()].into()).ok()?;
    let bytes = maps.get(&path)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let map = oxc_sourcemap::SourceMap::from_json_string(std::str::from_utf8(bytes).ok()?).ok()?;
    let token = map
        .lookup_cursor()
        .lookup_token(line.checked_sub(1)?, column.checked_sub(1)?)?;
    let source = map.get_source(token.get_source_id()?)?;
    if !bay_plugins::manifest::valid_path(source) || source.chars().any(char::is_control) {
        return None;
    }
    Some(format!(
        "{source}:{}:{}",
        token.get_src_line().checked_add(1)?,
        token.get_src_col().checked_add(1)?
    ))
}

pub async fn run(
    folder: &Path,
    command: Option<&str>,
    raw: Option<&str>,
) -> Result<Report, String> {
    let (package, source) =
        bay_plugins::files::checked_entry(folder, MAX_SOURCE).map_err(|e| e.0)?;
    if package.manifest.manifest_version != 2 {
        return Err("scratch tests require v2; use the existing sandbox for v1".into());
    }
    let manifest = &package.manifest;
    let mut invocation = if let Some(id) = command {
        if !manifest
            .contributes
            .commands
            .iter()
            .any(|c| c.id == id && !c.page)
            || !manifest.capabilities.iter().flatten().any(|g| {
                g.kind == Kind::CliCommand && matches!(&g.scope,Scope::Named{name} if name==id)
            })
        {
            return Err(
                "Command requires a declared, page-independent command and its cli.command grant"
                    .into(),
            );
        }
        let input = crate::plugin_host::input(raw)?;
        Some(json!({"kind":"command","id":id,"args":{"source":"cli","input":input}}))
    } else {
        None
    };
    let profile = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut services = Profile {
        manifest: &package.manifest,
        picker: None,
        // Startup-only tests simulate one user gesture. Exported CLI commands
        // and picker callbacks never have activation, even during startup.
        activated: command.is_none(),
        disk: Disk::new(
            profile.path().join("PluginData"),
            &package.manifest.id,
            "scratch",
        ),
        clipboard: None,
        secrets: BTreeMap::new(),
    };
    let source = std::str::from_utf8(&source).map_err(|_| "Plugin entry must be UTF-8")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let (child, mut input, output) = {
        use bay_script_engine::host::windows::{Mode, spawn};
        use std::os::windows::io::OwnedHandle;
        let (child, input, output) = spawn(&exe, Mode::Scratch).map_err(|e| e.to_string())?;
        let input = tokio::process::ChildStdin::from_std(OwnedHandle::from(input).into())
            .map_err(|e| e.to_string())?;
        let output = tokio::process::ChildStdout::from_std(OwnedHandle::from(output).into())
            .map_err(|e| e.to_string())?;
        (child, input, output)
    };
    #[cfg(not(windows))]
    let (mut child, mut input, output) = {
        let mut child = Command::new(exe)
            .arg(HOST)
            .env_clear()
            .current_dir(profile.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("missing host input")?;
        let output = child.stdout.take().ok_or("missing host output")?;
        (child, input, output)
    };
    let mut output = BufReader::new(output);
    let exchange = async {
        let mut request = json!({"kind":"start","source":source}).to_string();
        let mut calls = 0;
        let report = loop {
            request.push('\n');
            input.write_all(request.as_bytes()).await?;
            let mut bytes = Vec::new();
            (&mut output)
                .take(256 * 1024 + 1)
                .read_until(b'\n', &mut bytes)
                .await?;
            if bytes.pop() != Some(b'\n') {
                return Err(io::Error::other("oversized or incomplete host frame"));
            }
            let mut frame: Value = serde_json::from_slice(&bytes)?;
            let Some(method) = frame.get_mut("call").map(Value::take) else {
                if bytes.len() > MAX_REPLY {
                    return Err(io::Error::other("oversized host reply"));
                }
                let mut report = serde_json::from_value::<Report>(frame)?;
                if report.error.is_none()
                    && let Some(name) = services.picker.take()
                {
                    services.activated = false;
                    let granted = services.disk.grant_scratch(&name).is_ok();
                    request = json!({
                        "kind": "event",
                        "event": {"name":"files.picked","data":{"name":name,"granted":granted}}
                    })
                    .to_string();
                    continue;
                }
                if report.error.is_none()
                    && let Some(turn) = invocation.take()
                {
                    services.activated = false;
                    request = turn.to_string();
                    continue;
                }
                if package
                    .manifest
                    .capabilities
                    .iter()
                    .flatten()
                    .any(|c| c.kind == Kind::Secrets)
                {
                    report.logs.clear();
                    report.result = Value::Null;
                    report.location = None;
                    report.error = report
                        .error
                        .map(|_| "Plugin failed (private diagnostics)".into());
                }
                if let Some(error) = report.error.as_mut()
                    && let Some((line, column)) = report.location
                {
                    let position = original_position(folder, &package, line, column)
                        .unwrap_or_else(|| {
                            format!(
                                "{}:{line}:{column}",
                                manifest.main.as_deref().unwrap_or_default()
                            )
                        });
                    *error = format!("{error} ({position})");
                }
                break report;
            };
            calls += 1;
            if calls > 64 {
                return Err(io::Error::other("too many host calls"));
            }
            request =
                match services.call(method.as_str().unwrap_or_default(), frame["args"].take()) {
                    Ok(value) => json!({"ok":value}),
                    Err(error) => json!({"error":error}),
                }
                .to_string();
            if request.len() >= 1024 * 1024 {
                request = r#"{"error":"host response too large"}"#.to_owned();
            }
        };
        drop(input);
        #[cfg(windows)]
        let status = tokio::task::spawn_blocking(child.waiter()?).await??;
        #[cfg(not(windows))]
        let status = child.wait().await?;
        if !status.success() {
            return Err(io::Error::other(format!("host exited with {status}")));
        }
        Ok(report)
    };
    let result = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(2), exchange) => match result {
            Ok(value) => value.map_err(|e| format!("plugin host: {e}")),
            Err(_) => Err("plugin host deadline exceeded".into()),
        },
        _ = tokio::signal::ctrl_c() => Err("plugin test cancelled".into()),
    };
    #[cfg(not(windows))]
    if result.is_err() {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    result
}
