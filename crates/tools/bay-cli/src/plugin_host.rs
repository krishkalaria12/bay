//! Desktop operations always use the authenticated control file, never a page,
//! a caller-supplied WebSocket, a script expression or a shell command.
use std::path::{Path, PathBuf};
use std::time::Duration;

use bay_cli::{
    cdp::Cdp,
    control_client::{ControlClient, ControlClientError},
    endpoint,
    output::{fail, say},
};
use bay_plugins::manifest::{valid_id, valid_item_id};
use clap::{Args, Subcommand};
use serde_json::{Value, json};

#[derive(Subcommand)]
pub enum Command {
    /// show the desktop's installed plugins, status and commands
    List,
    /// show the signed plugin catalog
    Catalog,
    /// ask Bay to install a package folder or catalog plugin
    Install(Package),
    /// request an update using a local folder, catalog plugin or signed metadata
    Update {
        #[command(flatten)]
        package: Package,
        /// HTTPS signed metadata URL for the catalog publisher
        #[arg(long, requires = "catalog", conflicts_with = "path")]
        url: Option<String>,
    },
    /// ask Bay to remove a plugin
    Remove { id: String },
    /// ask Bay to watch an explicitly approved development package
    Dev {
        #[arg(default_value = ".")]
        folder: PathBuf,
    },
    /// invoke an installed command with a JSON argument
    Run {
        /// plugin-id:command
        name: String,
        /// JSON value passed as input, defaults to null
        #[arg(long)]
        input: Option<String>,
    },
}

#[derive(Args)]
pub struct Package {
    /// package folder, or metadata file when paired with --catalog
    #[arg(required_unless_present = "catalog")]
    path: Option<PathBuf>,
    /// trusted catalog plugin identifier
    #[arg(long)]
    catalog: Option<String>,
}

pub fn input(text: Option<&str>) -> Result<Value, String> {
    let text = text.unwrap_or("null");
    if text.len() > 32 * 1024 {
        return Err("--input exceeds 32 KiB".into());
    }
    serde_json::from_str(text).map_err(|_| "--input must be valid JSON".into())
}

fn plugin_id(id: &str) -> Result<&str, String> {
    valid_id(id)
        .then_some(id)
        .ok_or_else(|| "Invalid plugin ID".into())
}

fn absolute(path: &Path, file: bool) -> Result<String, String> {
    if path.is_symlink() || (file && !path.is_file()) || (!file && !path.is_dir()) {
        return Err(if file {
            "Expected a signed metadata file"
        } else {
            "Expected a plugin folder"
        }
        .into());
    }
    path.canonicalize()
        .map_err(|error| error.to_string())?
        .into_os_string()
        .into_string()
        .map_err(|_| "Plugin path must be UTF-8".into())
}

impl Package {
    fn args(self, url: Option<String>) -> Result<Value, String> {
        let mut args = json!({});
        if let Some(id) = self.catalog.as_deref() {
            args["id"] = json!(plugin_id(id)?);
        }
        if let Some(path) = self.path {
            args["path"] = json!(absolute(&path, self.catalog.is_some())?);
        }
        if let Some(raw) = url {
            let parsed = url::Url::parse(&raw).map_err(|_| "Invalid metadata URL")?;
            if parsed.scheme() != "https"
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.fragment().is_some()
            {
                return Err("Use an HTTPS metadata URL without credentials or a fragment".into());
            }
            args["url"] = json!(parsed.as_str());
        }
        Ok(args)
    }
}

impl Command {
    fn request(self) -> Result<Value, String> {
        let (op, args) = match self {
            Self::List => ("list", json!({})),
            Self::Catalog => ("catalog", json!({})),
            Self::Install(package) => ("install", package.args(None)?),
            Self::Update { package, url } => ("update", package.args(url)?),
            Self::Remove { id } => ("remove", json!({"id":plugin_id(&id)?})),
            Self::Dev { folder } => ("dev", json!({"path":absolute(&folder,false)?})),
            Self::Run { name, input: raw } => {
                let (id, command) = name
                    .split_once(':')
                    .filter(|(_, command)| valid_item_id(command))
                    .ok_or("Expected plugin-id:command")?;
                (
                    "run",
                    json!({"id":plugin_id(id)?,"command":command,"input":input(raw.as_deref())?}),
                )
            }
        };
        Ok(json!({"op":op,"args":args}))
    }
}

async fn exchange(cdp: &Cdp, mut request: Value) -> Result<Value, String> {
    loop {
        let mut response = cdp
            .call("Bay.plugins", &request, None, 5_000)
            .await
            .map_err(|e| {
                let message = e.message();
                if message.contains("isn't allowed") || message.contains("wasn't found") {
                    "Update Bay and its Chromium engine to enable plugin control.".to_owned()
                } else {
                    message
                }
            })?;
        if let Some(error) = response["error"].as_str() {
            return Err(error
                .chars()
                .filter(|c| !c.is_control())
                .take(1024)
                .collect());
        }
        if let Some(result) = response.get_mut("value") {
            return Ok(result.take());
        }
        let ticket = response["pending"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or("Unexpected Bay.plugins reply")?;
        request = json!({"poll":ticket});
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn run(command: Command) -> i32 {
    let request = match command.request() {
        Ok(value) => value,
        Err(error) => return fail(1, &format!("bay plugins: {error}")).status,
    };
    let op = request["op"].as_str().unwrap_or_default().to_owned();
    let args = request["args"].clone();

    // Fast path: use Bay's native control socket directly (sub-2 ms, zero 100 ms CDP polling).
    match ControlClient::connect(None, Duration::from_secs(5)).await {
        Ok(mut client) => {
            let method = format!("plugins.{op}");
            return tokio::select! {
                result = client.call(&method, args, Duration::from_secs(40)) => match result {
                    Ok(value) => {
                        say(&value.to_string());
                        0
                    }
                    Err(ControlClientError::Remote { message, .. }) => {
                        fail(1, &format!("bay plugins: {message}")).status
                    }
                    Err(err) => fail(err.exit_code(), &format!("bay plugins: {err}")).status,
                },
                _ = tokio::signal::ctrl_c() => 130,
            };
        }
        Err(ControlClientError::Unreachable(_)) => {
            // Fall through to legacy CDP bridge for older Bay builds without BayControl.sock.
        }
        Err(err) => return fail(err.exit_code(), &format!("bay plugins: {err}")).status,
    }

    let endpoint = match endpoint::require_control(&endpoint::data_root(None)) {
        Ok(endpoint) => endpoint,
        Err(error) => return fail(2, &format!("bay plugins: {error}")).status,
    };
    let cdp = Cdp::new();
    if let Err(error) = cdp.open(&endpoint.ws, 5_000).await {
        return fail(2, &format!("bay plugins: {error}")).status;
    }
    let status = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(40), exchange(&cdp, request)) => match result {
            Ok(Ok(value)) => {
                say(&value.to_string());
                0
            }
            Ok(Err(error)) => fail(1, &format!("bay plugins: {error}")).status,
            Err(_) => fail(2, "bay plugins: request timed out. Check status with bay plugins list before retrying").status,
        },
        _ = tokio::signal::ctrl_c() => 130,
    };
    cdp.close().await;
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Root {
        #[command(subcommand)]
        command: Command,
    }

    fn parse(args: &[&str]) -> Result<Value, String> {
        Root::try_parse_from(std::iter::once("plugins").chain(args.iter().copied()))
            .map_err(|error| error.to_string())?
            .command
            .request()
    }

    #[test]
    fn management_commands_select_explicit_distribution_sources() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path().to_str().unwrap();
        for op in ["dev", "install", "update"] {
            assert_eq!(
                parse(&[op, dir]).unwrap(),
                json!({"op":op,"args":{"path":folder.path().canonicalize().unwrap()}})
            );
        }
        let metadata = folder.path().join("signed.json");
        std::fs::write(&metadata, "{}").unwrap();
        for op in ["install", "update"] {
            assert_eq!(
                parse(&[op, "--catalog", "demo"]).unwrap(),
                json!({"op":op,"args":{"id":"demo"}})
            );
            assert_eq!(
                parse(&[op, "--catalog", "demo", metadata.to_str().unwrap()]).unwrap(),
                json!({"op":op,"args":{"id":"demo","path":metadata.canonicalize().unwrap()}})
            );
            assert!(parse(&[op, "--catalog", "demo", dir]).is_err());
            assert!(parse(&[op]).is_err());
        }
        let url = "https://example.org/signed.json";
        assert_eq!(
            parse(&["update", "--catalog", "demo", "--url", url]).unwrap(),
            json!({"op":"update","args":{"id":"demo","url":url}})
        );
        assert!(
            parse(&[
                "update",
                "--catalog",
                "demo",
                "--url",
                url,
                metadata.to_str().unwrap()
            ])
            .is_err()
        );
        assert!(parse(&["update", "--url", url]).is_err());
        assert_eq!(
            parse(&["remove", "demo"]).unwrap(),
            json!({"op":"remove","args":{"id":"demo"}})
        );
        for op in ["list", "catalog"] {
            assert_eq!(parse(&[op]).unwrap(), json!({"op":op,"args":{}}));
        }
    }
}
