//! Where the running Bay is: `--ws`, else `--port`, else `$BAY_CDP_URL`, else the data folder's control file.
//!
//! Mirrors apps/cli/src/endpoint.ts. The control file is a bearer token, so it is only read from a plain file the
//! current user owns and nobody else can read.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;
use url::Url;

use crate::redact::{add_secret, quote_token};
use crate::util::{as_string, expand_home, home_dir, is_record};

pub const NOT_REACHABLE: &str =
    "Bay isn't running, or \"Let the bay command control Bay\" is off in Settings.";
pub const CONTROL_FILE: &str = "BayControl.json";

const MAX_CONTROL_FILE: u64 = 64 * 1024;
const PORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct EndpointError(pub String);

impl EndpointError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// Where a command may look for Bay.
#[derive(Debug, Clone, Default)]
pub struct EndpointChoice {
    pub ws: Option<String>,
    pub port: Option<i64>,
    pub data_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Endpoint {
    /// The browser's DevTools WebSocket, with the token query.
    pub ws: String,
    /// What to name when the connection is lost: `--ws`, `BAY_CDP_URL`, the control file's path.
    pub source: String,
    /// Whether `--ws`, `--port` or `$BAY_CDP_URL` chose it (else the control file).
    pub explicit: bool,
    /// Bay's own "which page is in front", when the control file says.
    pub active: Option<String>,
}

/// Where the installed Bay keeps its data: the app's container on macOS, the local app data on Windows, the XDG
/// config dir on Linux.
pub fn installed_data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .join("Library")
            .join("Application Support")
            .join("in.krishkalaria.bay")
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join("AppData").join("Local"))
            .join("Bay")
            .join("User Data")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("bay")
    }
}

/// Where the browser's own files live under a data root: macOS nests them under Chromium.
pub fn chromium_root(root: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        root.join("Chromium")
    }
    #[cfg(not(target_os = "macos"))]
    {
        root.to_path_buf()
    }
}

/// The data root a command uses: `--data-dir`, else `$BAY_DATA_DIR`, else the installed Bay's.
pub fn data_root(data_dir: Option<&str>) -> PathBuf {
    explicit_data_root(data_dir).unwrap_or_else(installed_data_dir)
}

/// The data root only when the command named one; a run with neither `--data-dir` nor `$BAY_DATA_DIR` gets `None`.
pub fn explicit_data_root(data_dir: Option<&str>) -> Option<PathBuf> {
    if let Some(root) = data_dir {
        return Some(PathBuf::from(expand_home(root)));
    }
    std::env::var_os("BAY_DATA_DIR")
        .filter(|value| !value.is_empty())
        .map(|root| PathBuf::from(expand_home(&root.to_string_lossy())))
}

/// Resolves the endpoint a command connects to, however it was chosen.
pub async fn resolve_endpoint(choice: &EndpointChoice) -> Result<Endpoint, EndpointError> {
    if let Some(ws) = choice.ws.as_deref() {
        return from_ws(ws, "--ws");
    }
    if let Some(port) = choice.port {
        return from_port(port).await;
    }
    if let Some(ws) = std::env::var_os("BAY_CDP_URL").filter(|v| !v.is_empty()) {
        return from_ws(&ws.to_string_lossy(), "BAY_CDP_URL");
    }
    require_control(&data_root(choice.data_dir.as_deref()))
}

/// The control file's endpoint, as a command that has a data root already.
pub fn require_control(root: &Path) -> Result<Endpoint, EndpointError> {
    from_control_file(&chromium_root(root).join(CONTROL_FILE))
}

fn from_ws(url: &str, source: &str) -> Result<Endpoint, EndpointError> {
    let bad = || {
        EndpointError::new(format!(
            "{source} must be a ws://host:port/devtools/browser/<id> URL"
        ))
    };
    let parsed = Url::parse(url).map_err(|_| bad())?;
    if !matches!(parsed.scheme(), "ws" | "wss")
        || parsed.host_str().is_none_or(str::is_empty)
        || !parsed.path().starts_with("/devtools/browser/")
    {
        return Err(bad());
    }
    if let Some(token) = parsed
        .query_pairs()
        .find_map(|(k, v)| (k == "token" && !v.is_empty()).then(|| v.into_owned()))
    {
        add_secret(&token);
    }
    Ok(Endpoint {
        ws: parsed.to_string(),
        source: source.to_owned(),
        explicit: true,
        active: None,
    })
}

async fn from_port(port: i64) -> Result<Endpoint, EndpointError> {
    if !(1..=65535).contains(&port) {
        return Err(EndpointError::new(format!(
            "--port must be between 1 and 65535, not {port}"
        )));
    }
    let body = tokio::time::timeout(
        PORT_TIMEOUT,
        crate::http::get_json(&format!("http://127.0.0.1:{port}/json/version")),
    )
    .await
    .map_err(|_| {
        EndpointError::new(format!(
            "no DevTools server answers on 127.0.0.1:{port} (timed out)"
        ))
    })?
    .map_err(|e| {
        EndpointError::new(format!(
            "no DevTools server answers on 127.0.0.1:{port} ({e})"
        ))
    })?;

    let ws = as_string(
        is_record(&body)
            .then(|| body.get("webSocketDebuggerUrl"))
            .flatten(),
    )
    .ok_or_else(|| {
        EndpointError::new(format!(
            "127.0.0.1:{port}/json/version has no webSocketDebuggerUrl"
        ))
    })?;
    from_ws(ws, &format!("--port {port}"))
}

fn valid_browser_path(path: &str) -> bool {
    path.strip_prefix("/devtools/browser/").is_some_and(|id| {
        (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn valid_token(token: &str) -> bool {
    (16..=1024).contains(&token.len()) && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// The control file's endpoint. `BayControl.json` holds the port, the browser path and a bearer token.
pub fn from_control_file(path: &Path) -> Result<Endpoint, EndpointError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| CONTROL_FILE.to_owned());
    let fail = |msg: &str| EndpointError::new(format!("{NOT_REACHABLE} ({name} {msg})"));

    let mut file = open_control_file(path, &name)?;
    let metadata = file.metadata().map_err(|e| fail(&e.to_string()))?;
    if !metadata.is_file() {
        return Err(fail("isn't a regular file"));
    }
    crate::control_file_security::check_control_file(path, &metadata, &file)
        .map_err(|e| fail(&e))?;
    if metadata.len() > MAX_CONTROL_FILE {
        return Err(fail("is too big"));
    }

    let mut raw = String::new();
    file.read_to_string(&mut raw)
        .map_err(|e| fail(&e.to_string()))?;
    let control: Value = serde_json::from_str(&raw).map_err(|_| fail("isn't valid JSON"))?;
    if !is_record(&control) {
        return Err(fail("isn't valid"));
    }

    let port = control["port"]
        .as_i64()
        .filter(|p| (1..=65535).contains(p))
        .ok_or_else(|| fail("has no valid port"))?;
    let browser = as_string(control.get("browser"))
        .filter(|b| valid_browser_path(b))
        .ok_or_else(|| fail("has no valid browser path"))?;
    let token = as_string(control.get("token"))
        .filter(|t| valid_token(t))
        .ok_or_else(|| fail("has no valid token"))?;
    add_secret(token);

    if control["pid"]
        .as_i64()
        .is_none_or(|pid| pid <= 1 || !alive(pid as u32))
    {
        return Err(EndpointError::new(NOT_REACHABLE));
    }

    let query = format!("token={}", quote_token(token));
    Ok(Endpoint {
        ws: format!("ws://127.0.0.1:{port}{browser}?{query}"),
        source: path.to_string_lossy().into_owned(),
        explicit: false,
        active: Some(format!("http://127.0.0.1:{port}/bay/active?{query}")),
    })
}

fn open_control_file(path: &Path, name: &str) -> Result<std::fs::File, EndpointError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            EndpointError::new(NOT_REACHABLE)
        } else if is_symlink_loop(&error) {
            EndpointError::new(format!("{NOT_REACHABLE} ({name} is a symbolic link)"))
        } else {
            EndpointError::new(format!("{NOT_REACHABLE} ({name} {error})"))
        }
    })
}

fn is_symlink_loop(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ELOOP)
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

/// Whether a pid is still running; a pid another user owns still exists.
pub fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: kill with signal 0 only checks that the pid exists.
        let res = unsafe { libc::kill(pid as libc::pid_t, 0) };
        res == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ws_urls_that_are_not_devtools() {
        assert!(from_ws("http://127.0.0.1:1/devtools/browser/x", "--ws").is_err());
        assert!(from_ws("ws://127.0.0.1:1/other", "--ws").is_err());
        assert!(
            from_ws(
                "ws://127.0.0.1:1/devtools/browser/x?token=abcdefghijklmnop",
                "--ws"
            )
            .is_ok()
        );
    }
}
