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

use crate::endpoint::EndpointChoice;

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
    DaemonConfig {
        protocol: DAEMON_PROTOCOL,
        key,
        session,
        browse_dir: browse_dir(opts.data_dir.as_deref()),
        data_dir: opts.data_dir.clone(),
        ws: opts.ws.clone(),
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

    let mut cold_start = false;
    let first_attempt = try_round_trip(&config, cmd, &params, timeout).await;
    match first_attempt {
        Ok(value) => return Ok(BrowseReply { value, cold_start }),
        Err(BrowseClientError::Remote { code, message }) => {
            return Err(BrowseClientError::Remote { code, message });
        }
        Err(BrowseClientError::Transport(_)) if !spawn_if_missing => {
            return Err(BrowseClientError::Transport(
                "No browse daemon is running for this session.".to_owned(),
            ));
        }
        Err(BrowseClientError::Transport(_)) => {}
    }

    // Cold start: spawn detached daemon passing config exclusively over stdin.
    cold_start = true;
    spawn_detached_daemon(&config).map_err(BrowseClientError::Transport)?;

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match try_round_trip(&config, cmd, &params, timeout).await {
            Ok(value) => return Ok(BrowseReply { value, cold_start }),
            Err(BrowseClientError::Remote { code, message }) => {
                return Err(BrowseClientError::Remote { code, message });
            }
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(err);
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    }
}

fn spawn_detached_daemon(config: &DaemonConfig) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("couldn't locate current bay executable: {e}"))?;
    let mut cmd = Command::new(&exe);
    cmd.arg(DAEMON_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Start in its own session so Ctrl-C in the user's shell doesn't kill the warm daemon.
        unsafe {
            cmd.pre_exec(|| {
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

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("couldn't spawn browse daemon: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let payload = serde_json::to_vec(config)
            .map_err(|e| format!("couldn't serialize daemon config: {e}"))?;
        let _ = stdin.write_all(&payload);
        let _ = stdin.flush();
    }
    // Intentionally do not wait on `child`: it runs detached in the background.
    Ok(())
}

#[cfg(unix)]
async fn try_round_trip(
    config: &DaemonConfig,
    cmd: &str,
    params: &Value,
    timeout: Duration,
) -> Result<Value, BrowseClientError> {
    use tokio::net::UnixStream;

    let sock_path = config.browse_dir.join(format!("{}.sock", config.key));
    let stream = tokio::time::timeout(Duration::from_secs(1), UnixStream::connect(&sock_path))
        .await
        .map_err(|_| BrowseClientError::Transport("browse daemon connect timed out".into()))?
        .map_err(|e| BrowseClientError::Transport(format!("couldn't connect to daemon: {e}")))?;

    let (reader, mut writer) = stream.into_split();
    let mut line = serde_json::to_string(&json!({
        "id": 1,
        "cmd": cmd,
        "params": params,
    }))
    .unwrap_or_else(|_| "{}".into());
    line.push('\n');

    writer
        .write_all(line.as_bytes())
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

#[cfg(windows)]
async fn try_round_trip(
    config: &DaemonConfig,
    cmd: &str,
    params: &Value,
    timeout: Duration,
) -> Result<Value, BrowseClientError> {
    use tokio::net::TcpStream;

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
        .ok_or_else(|| BrowseClientError::Transport("endpoint missing token".into()))?;

    let stream = tokio::time::timeout(
        Duration::from_secs(1),
        TcpStream::connect(("127.0.0.1", port as u16)),
    )
    .await
    .map_err(|_| BrowseClientError::Transport("browse daemon connect timed out".into()))?
    .map_err(|e| BrowseClientError::Transport(format!("couldn't connect to daemon: {e}")))?;

    let (reader, mut writer) = stream.into_split();
    let req = serde_json::to_string(&json!({
        "id": 1,
        "cmd": cmd,
        "params": params,
    }))
    .unwrap_or_else(|_| "{}".into());
    let payload = format!("AUTH {token}\n{req}\n");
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
