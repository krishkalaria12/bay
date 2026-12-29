//! Auto-spawning client for the persistent `bay browse` session daemon.
//!
//! Connects to `<data-dir>/Browse/<key>.sock` (or authenticated loopback port on Windows). When no
//! daemon is running for that session key, spawns a detached `bay __browse-daemon` process passing
//! the bootstrap config exclusively over stdin (never argv/env), waits up to 3s for readiness, and
//! streams NDJSON commands.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::caller::detect_caller;
use crate::endpoint::EndpointChoice;

#[cfg(unix)]
use super::with_socket_path;
use super::{
    DAEMON_ARG, DAEMON_PROTOCOL, DEFAULT_IDLE_CDP_DROP_SECS, DEFAULT_IDLE_EXIT_SECS, DaemonConfig,
    browse_dir, daemon_key, ensure_private_browse_dir, resolve_session_name,
};

#[derive(Clone, Debug)]
pub struct BrowseClientOptions {
    pub session: Option<String>,
    pub data_dir: Option<String>,
    pub ws: Option<String>,
    pub port: Option<i64>,
    pub idle_cdp_drop_secs: Option<u64>,
    pub idle_exit_secs: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum BrowseClientError {
    Remote { code: String, message: String },
    Transport(String),
}

impl BrowseClientError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Remote { code, .. } if code == "outcome_unknown" => 3,
            Self::Remote { code, .. } if code == "unreachable" => 2,
            Self::Remote { .. } => 1,
            Self::Transport(_) => 2,
        }
    }
}

impl std::fmt::Display for BrowseClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote { code, message } => {
                if code == "outcome_unknown" {
                    write!(f, "[outcome_unknown] {message}")
                } else {
                    write!(f, "{message}")
                }
            }
            Self::Transport(msg) => f.write_str(msg),
        }
    }
}

#[derive(Debug)]
pub struct BrowseReply {
    pub value: Value,
    pub cold_start: bool,
}

/// Builds the deterministic `DaemonConfig` for a client invocation.
pub fn build_config(opts: &BrowseClientOptions) -> DaemonConfig {
    let session = resolve_session_name(opts.session.as_deref());
    let choice = EndpointChoice {
        ws: opts.ws.clone(),
        port: opts.port,
        data_dir: opts.data_dir.clone(),
    };
    let key = daemon_key(&choice, &session);
    // Freeze the endpoint before detaching. A URL from the environment has the same
    // precedence over native socket discovery as --ws, but yields to --port.
    let ws = match (choice.ws, choice.port) {
        (None, None) => std::env::var_os("BAY_CDP_URL")
            .filter(|url| !url.is_empty())
            .map(|url| url.to_string_lossy().into_owned()),
        (ws, _) => ws,
    };
    DaemonConfig {
        protocol: DAEMON_PROTOCOL,
        key,
        session,
        browse_dir: browse_dir(opts.data_dir.as_deref()),
        data_dir: choice.data_dir,
        ws,
        port: opts.port,
        idle_cdp_drop_secs: opts
            .idle_cdp_drop_secs
            .unwrap_or(DEFAULT_IDLE_CDP_DROP_SECS),
        idle_exit_secs: opts.idle_exit_secs.unwrap_or(DEFAULT_IDLE_EXIT_SECS),
    }
}

/// Sends one command to the session daemon, auto-spawning it detached on cold start (unless
/// `spawn_if_missing` is false, e.g. for `bay browse stop` when no daemon is running).
pub async fn send_command(
    opts: &BrowseClientOptions,
    cmd: &str,
    params: Value,
    timeout: Duration,
    spawn_if_missing: bool,
) -> Result<BrowseReply, BrowseClientError> {
    let config = build_config(opts);
    ensure_private_browse_dir(&config.browse_dir).map_err(BrowseClientError::Transport)?;

    let (link, cold_start) = match connect(&config).await {
        Ok(link) => (link, false),
        Err(_) if !spawn_if_missing => {
            return Err(BrowseClientError::Transport(
                "No browse daemon is running for this session.".to_owned(),
            ));
        }
        Err(_) => (start_daemon(&config).await?, true),
    };

    // Sent once: a command that got no answer may still have run.
    let value = round_trip(link, cmd, &params, timeout).await?;
    Ok(BrowseReply { value, cold_start })
}

/// Spawns the detached daemon, passing its config exclusively over stdin, and connects once it listens.
async fn start_daemon(config: &DaemonConfig) -> Result<DaemonLink, BrowseClientError> {
    spawn_detached_daemon(config).map_err(BrowseClientError::Transport)?;

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match connect(config).await {
            Ok(link) => return Ok(link),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => tokio::time::sleep(Duration::from_millis(25)).await,
        }
    }
}

fn spawn_detached_daemon(config: &DaemonConfig) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("couldn't locate current bay executable: {e}"))?;
    let mut cmd = Command::new(&exe);
    cmd.arg(DAEMON_ARG)
        .env_remove("BAY_CDP_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        #[cfg(target_os = "macos")]
        let credential = crate::control_client::pairing_fd();
        #[cfg(target_os = "macos")]
        if let Some(fd) = credential {
            cmd.env("BAY_CONTROL_FD", fd.to_string());
        }
        // SAFETY: both operations are async-signal-safe. Only this trusted
        // child needs to reconnect to Bay when an idle CDP connection drops.
        unsafe {
            cmd.pre_exec(move || {
                #[cfg(target_os = "macos")]
                if let Some(fd) = credential
                    && libc::fcntl(fd, libc::F_SETFD, 0) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    #[cfg(windows)]
    let _std_handles = win_spawn::UninheritedStdHandles::acquire();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("couldn't spawn browse daemon: {e}"))?;
    #[cfg(windows)]
    drop(_std_handles);
    if let Some(mut stdin) = child.stdin.take() {
        let payload = serde_json::to_vec(config)
            .map_err(|e| format!("couldn't serialize daemon config: {e}"))?;
        let _ = stdin.write_all(&payload);
        let _ = stdin.flush();
    }
    // Intentionally do not wait on `child`: it runs detached in the background.
    Ok(())
}

#[cfg(windows)]
mod win_spawn {
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use windows_sys::Win32::Foundation::{
        GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
        SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    static LOCK: Mutex<()> = Mutex::new(());

    /// Temporarily clears `HANDLE_FLAG_INHERIT` on this process's own standard handles
    /// so a detached daemon cannot inherit a caller's stdout/stderr pipes and stall
    /// `Command::output()` or shell redirections until the daemon exits.
    pub(super) struct UninheritedStdHandles {
        _guard: MutexGuard<'static, ()>,
        restored: Vec<HANDLE>,
    }

    impl UninheritedStdHandles {
        pub(super) fn acquire() -> Self {
            let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
            let mut restored = Vec::with_capacity(3);
            for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                unsafe {
                    let handle = GetStdHandle(which);
                    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                        continue;
                    }
                    let mut flags: u32 = 0;
                    if GetHandleInformation(handle, &mut flags) != 0
                        && (flags & HANDLE_FLAG_INHERIT) != 0
                        && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) != 0
                    {
                        restored.push(handle);
                    }
                }
            }
            Self {
                _guard: guard,
                restored,
            }
        }
    }

    impl Drop for UninheritedStdHandles {
        fn drop(&mut self) {
            for &handle in &self.restored {
                unsafe {
                    let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                }
            }
        }
    }
}

/// An open connection to a session's daemon.
struct DaemonLink {
    #[cfg(unix)]
    stream: tokio::net::UnixStream,
    #[cfg(windows)]
    stream: tokio::net::TcpStream,
    /// Sent ahead of the command where the socket alone doesn't say who is calling.
    #[cfg(windows)]
    token: String,
}

#[cfg(unix)]
async fn connect(config: &DaemonConfig) -> Result<DaemonLink, BrowseClientError> {
    let sock_name = format!("{}.sock", config.key);
    let stream = with_socket_path(&config.browse_dir, &sock_name, |path| {
        let stream = std::os::unix::net::UnixStream::connect(path)?;
        stream.set_nonblocking(true)?;
        tokio::net::UnixStream::from_std(stream)
    })
    .map_err(|e| BrowseClientError::Transport(format!("couldn't connect to daemon: {e}")))?;
    Ok(DaemonLink { stream })
}

#[cfg(windows)]
async fn connect(config: &DaemonConfig) -> Result<DaemonLink, BrowseClientError> {
    let ep_path = config.browse_dir.join(format!("{}.endpoint", config.key));
    let raw = std::fs::read_to_string(&ep_path)
        .map_err(|e| BrowseClientError::Transport(format!("no daemon endpoint: {e}")))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| BrowseClientError::Transport(format!("invalid endpoint JSON: {e}")))?;
    let port = parsed
        .get("port")
        .and_then(Value::as_u64)
        .ok_or_else(|| BrowseClientError::Transport("endpoint missing port".into()))?;
    let token = parsed
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowseClientError::Transport("endpoint missing token".into()))?
        .to_owned();
    let stream = tokio::time::timeout(
        Duration::from_secs(1),
        tokio::net::TcpStream::connect(("127.0.0.1", port as u16)),
    )
    .await
    .map_err(|_| BrowseClientError::Transport("browse daemon connect timed out".into()))?
    .map_err(|e| BrowseClientError::Transport(format!("couldn't connect to daemon: {e}")))?;
    Ok(DaemonLink { stream, token })
}

/// Sends one command and waits for its answer.
async fn round_trip(
    link: DaemonLink,
    cmd: &str,
    params: &Value,
    timeout: Duration,
) -> Result<Value, BrowseClientError> {
    let request = json!({ "id": 1, "cmd": cmd, "params": params, "caller": detect_caller() });
    #[cfg(unix)]
    let payload = match super::daemon_token() {
        Some(token) => format!("AUTH {token}\n{request}\n"),
        None => format!("{request}\n"),
    };
    #[cfg(windows)]
    let payload = format!("AUTH {}\n{request}\n", link.token);

    let (reader, mut writer) = link.stream.into_split();
    writer
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| BrowseClientError::Transport(format!("daemon write failed: {e}")))?;
    writer
        .flush()
        .await
        .map_err(|e| BrowseClientError::Transport(format!("daemon flush failed: {e}")))?;

    let mut lines = BufReader::new(reader);
    let mut reply_line = String::new();
    let n = tokio::time::timeout(timeout, lines.read_line(&mut reply_line))
        .await
        .map_err(|_| {
            BrowseClientError::Transport(format!(
                "browse command '{cmd}' timed out after {:.1}s",
                timeout.as_secs_f64()
            ))
        })?
        .map_err(|e| BrowseClientError::Transport(format!("daemon read failed: {e}")))?;
    if n == 0 {
        return Err(BrowseClientError::Transport(
            "browse daemon closed the connection unexpectedly".into(),
        ));
    }
    parse_reply(&reply_line)
}

fn parse_reply(line: &str) -> Result<Value, BrowseClientError> {
    let parsed: Value = serde_json::from_str(line)
        .map_err(|e| BrowseClientError::Transport(format!("invalid daemon JSON reply: {e}")))?;
    if let Some(err) = parsed.get("error") {
        let code = err
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("failed")
            .to_owned();
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("browse command failed")
            .to_owned();
        return Err(BrowseClientError::Remote { code, message });
    }
    Ok(parsed.get("result").cloned().unwrap_or(Value::Null))
}
