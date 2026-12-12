//! A single scratch run. The child receives only the validated entry bytes on stdin.
use bay_script_engine::scratch::{self, MAX_REPLY, MAX_SOURCE, Report};
use std::io::{self, Read};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub const HOST: &str = "--internal-plugin-test-host";

pub fn host() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = Vec::new();
    io::stdin()
        .take(MAX_SOURCE as u64 + 1)
        .read_to_end(&mut source)?;
    let report = scratch::evaluate(source, Default::default())?;
    serde_json::to_writer(io::stdout().lock(), &report)?;
    Ok(())
}

pub async fn run(folder: &Path) -> Result<Report, String> {
    let (package, source) =
        bay_plugins::files::checked_entry(folder, MAX_SOURCE).map_err(|e| e.0)?;
    if package.manifest.manifest_version != 2 {
        return Err("scratch tests require v2; use the existing sandbox for v1".into());
    }
    let profile = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg(HOST)
        .env_clear()
        .current_dir(profile.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().ok_or("missing host input")?;
    let mut output = child
        .stdout
        .take()
        .ok_or("missing host output")?
        .take(MAX_REPLY as u64 + 1);
    let exchange = async {
        input.write_all(&source).await?;
        drop(input);
        let mut bytes = Vec::new();
        output.read_to_end(&mut bytes).await?;
        if bytes.len() > MAX_REPLY {
            return Err(io::Error::other("oversized host reply"));
        }
        let status = child.wait().await?;
        if !status.success() {
            return Err(io::Error::other(format!("host exited with {status}")));
        }
        Ok(serde_json::from_slice::<Report>(&bytes)?)
    };
    let result = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(2), exchange) => match result {
            Ok(value) => value.map_err(|e| format!("plugin host: {e}")),
            Err(_) => Err("plugin host deadline exceeded".into()),
        },
        _ = tokio::signal::ctrl_c() => Err("plugin test cancelled".into()),
    };
    if result.is_err() {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    result
}
