//! Native local control socket client (`BayControl.sock`) for sub-2 ms Bay desktop RPCs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::caller::detect_caller;
use crate::endpoint::{NOT_REACHABLE, data_root};

pub const SOCKET_NAME: &str = "BayControl.sock";
pub const PROTOCOL: u64 = 1;
pub const MAX_LINE_BYTES: usize = 1024 * 1024;
pub const MAX_JSON_DEPTH: usize = 64;
pub const DEFAULT_TIMEOUT_SECS: f64 = 30.0;
pub const MAX_TIMEOUT_SECS: f64 = 600.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlClientError {
    /// Bay is not running, terminal control is off, or the native socket is absent.
    Unreachable(String),
    /// The socket disconnected after sending a request; the outcome is unknown.
    ConnectionLost(String),
    /// Bay answered with a structured protocol/method error.
    Remote { code: String, message: String },
    /// Client-side invalid arguments or oversized request (nothing was sent).
    Usage(String),
}

impl ControlClientError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Remote { .. } => 1,
            Self::Unreachable(_) | Self::ConnectionLost(_) | Self::Usage(_) => 2,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Unreachable(m) | Self::ConnectionLost(m) | Self::Usage(m) => m.clone(),
            Self::Remote { message, .. } => message.clone(),
        }
    }
}

impl std::fmt::Display for ControlClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

#[cfg(unix)]
type Stream = tokio::net::UnixStream;
#[cfg(not(unix))]
type Stream = tokio::net::TcpStream;

/// Connected NDJSON client to Bay's native control socket.
pub struct ControlClient {
    reader: tokio::io::Lines<BufReader<tokio::io::ReadHalf<Stream>>>,
    writer: tokio::io::WriteHalf<Stream>,
    next_id: AtomicU64,
    pub hello: Value,
}

/// Bay starts its native server in the document directory on every desktop.
pub fn socket_path(data_dir: Option<&str>) -> PathBuf {
    socket_path_for_root(&data_root(data_dir))
}

pub(crate) fn socket_path_for_root(root: &Path) -> PathBuf {
    let mut path = crate::browsing::documents_root(root);
    path.push(SOCKET_NAME);
    path
}

impl ControlClient {
    /// Connects to Bay's native control socket and completes the `hello` handshake.
    pub async fn connect(
        data_dir: Option<&str>,
        timeout: Duration,
    ) -> Result<Self, ControlClientError> {
        Self::connect_path(&socket_path(data_dir), timeout).await
    }

    /// Connects to an explicit control socket path and completes the `hello` handshake.
    pub async fn connect_path(path: &Path, timeout: Duration) -> Result<Self, ControlClientError> {
        let stream = open_stream(path, timeout).await?;
        let caller = detect_caller();
        let params = json!({"protocol": PROTOCOL, "caller": caller});
        #[cfg(target_os = "macos")]
        let params = if pairing_fd().is_some() {
            let key = client_key().ok_or_else(|| ControlClientError::Usage(LOST_PAIRING.into()))?;
            let mut params = params;
            params["token"] = Value::String(native_token(&stream, &key)?);
            params
        } else {
            params
        };
        let mut client = Self::from_stream(stream);
        client.hello = client.call("hello", params, timeout).await?;
        Ok(client)
    }

    fn from_stream(stream: Stream) -> Self {
        let (read_half, write_half) = tokio::io::split(stream);
        Self {
            reader: BufReader::new(read_half).lines(),
            writer: write_half,
            next_id: AtomicU64::new(1),
            hello: Value::Null,
        }
    }

    /// Reads the next pushed NDJSON event frame from a subscribed control connection.
    /// Returns `Ok(None)` cleanly on EOF (e.g. Bay quit or disabled control).
    pub async fn next_event(&mut self) -> Result<Option<Value>, ControlClientError> {
        // A scheduler tick can cancel this future mid-frame. Lines keeps partial bytes.
        match self.reader.next_line().await {
            Ok(None) => Ok(None),
            Ok(Some(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return Ok(Some(Value::Null));
                }
                serde_json::from_str::<Value>(trimmed)
                    .map(Some)
                    .map_err(|err| {
                        ControlClientError::ConnectionLost(format!(
                            "Bay sent malformed event JSON: {err}"
                        ))
                    })
            }
            Err(err) => Err(ControlClientError::ConnectionLost(format!(
                "Event stream disconnected ({err})."
            ))),
        }
    }

    /// Sends one NDJSON RPC request and awaits its reply within `timeout`.
    pub async fn call(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ControlClientError> {
        if !params.is_object() {
            return Err(ControlClientError::Usage(
                "params must be a JSON object.".to_owned(),
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::AcqRel);
        let frame = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let mut encoded =
            serde_json::to_vec(&frame).map_err(|err| ControlClientError::Usage(err.to_string()))?;
        encoded.push(b'\n');
        if encoded.len() > MAX_LINE_BYTES {
            return Err(ControlClientError::Usage(format!(
                "Request exceeds the {MAX_LINE_BYTES}-byte socket limit."
            )));
        }

        tokio::time::timeout(timeout, async {
            self.writer.write_all(&encoded).await?;
            self.writer.flush().await
        })
        .await
        .map_err(|_| {
            ControlClientError::ConnectionLost(
                "Timed out sending request to Bay; the command may or may not have run.".to_owned(),
            )
        })?
        .map_err(|err| {
            ControlClientError::ConnectionLost(format!(
                "Lost the connection to Bay while sending ({err})."
            ))
        })?;

        let line = tokio::time::timeout(timeout, self.reader.next_line())
            .await
            .map_err(|_| {
                ControlClientError::ConnectionLost(
                    "Bay didn't answer in time; the command may still have run.".to_owned(),
                )
            })?
            .map_err(|err| {
                ControlClientError::ConnectionLost(format!(
                    "Lost the connection to Bay before it answered ({err})."
                ))
            })?;

        let Some(line) = line else {
            return Err(ControlClientError::ConnectionLost(
                "Bay closed the connection before answering; the command may or may not have run."
                    .to_owned(),
            ));
        };

        let reply: Value = serde_json::from_str(line.trim_end()).map_err(|_| {
            ControlClientError::ConnectionLost("Bay returned malformed JSON.".to_owned())
        })?;
        let Some(obj) = reply.as_object() else {
            return Err(ControlClientError::ConnectionLost(
                "Bay returned an invalid response envelope.".to_owned(),
            ));
        };
        if let Some(error) = obj.get("error").and_then(Value::as_object) {
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("failed")
                .to_owned();
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("The request failed.")
                .to_owned();
            return Err(ControlClientError::Remote { code, message });
        }
        if let Some(result) = obj.get("result") {
            return Ok(result.clone());
        }
        Err(ControlClientError::ConnectionLost(
            "Bay's answer contained neither a result nor an error.".to_owned(),
        ))
    }
}

#[cfg(unix)]
async fn open_stream(path: &Path, timeout: Duration) -> Result<Stream, ControlClientError> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};

    let meta = std::fs::symlink_metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ControlClientError::Unreachable(NOT_REACHABLE.to_owned())
        } else {
            ControlClientError::Unreachable(format!("{NOT_REACHABLE} ({err})"))
        }
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
        return Err(ControlClientError::Unreachable(format!(
            "{} isn't a control socket.",
            path.display()
        )));
    }
    // SAFETY: `geteuid` has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if meta.uid() != euid || (meta.permissions().mode() & 0o077) != 0 {
        return Err(ControlClientError::Unreachable(format!(
            "{} must be owned by you with mode 0600.",
            path.display()
        )));
    }

    tokio::time::timeout(timeout, tokio::net::UnixStream::connect(path))
        .await
        .map_err(|_| {
            ControlClientError::Unreachable(format!("Timed out connecting to {}.", path.display()))
        })?
        .map_err(|err| {
            if matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) {
                ControlClientError::Unreachable(NOT_REACHABLE.to_owned())
            } else {
                ControlClientError::Unreachable(format!("{NOT_REACHABLE} ({err})"))
            }
        })
}

#[cfg(not(unix))]
async fn open_stream(path: &Path, timeout: Duration) -> Result<Stream, ControlClientError> {
    let raw = std::fs::read_to_string(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ControlClientError::Unreachable(NOT_REACHABLE.to_owned())
        } else {
            ControlClientError::Unreachable(format!("{NOT_REACHABLE} ({err})"))
        }
    })?;
    let desc: Value = serde_json::from_str(&raw)
        .map_err(|_| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?;
    let port = desc
        .get("port")
        .and_then(Value::as_u64)
        .filter(|p| (1..=65535).contains(p))
        .ok_or_else(|| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?
        as u16;
    let token = desc
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?;
    crate::redact::add_secret(token);

    let mut stream =
        tokio::time::timeout(timeout, tokio::net::TcpStream::connect(("127.0.0.1", port)))
            .await
            .map_err(|_| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?
            .map_err(|_| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?;
    let auth = format!("AUTH {token}\n");
    stream
        .write_all(auth.as_bytes())
        .await
        .map_err(|_| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?;
    stream
        .flush()
        .await
        .map_err(|_| ControlClientError::Unreachable(NOT_REACHABLE.to_owned()))?;
    Ok(stream)
}

/// Parses `--params JSON|-` and `-p key=value` / `-p key:=json` into a clean JSON object.
pub fn parse_call_params(
    raw_params: Option<&str>,
    stdin_text: Option<&str>,
    pairs: &[String],
) -> Result<Value, String> {
    let mut map = if let Some(raw) = raw_params {
        let source = if raw == "-" {
            stdin_text.ok_or_else(|| "--params - requires JSON on stdin".to_owned())?
        } else {
            raw
        };
        if source.len() > MAX_LINE_BYTES {
            return Err(format!("params exceed {MAX_LINE_BYTES} bytes"));
        }
        if source.trim().is_empty() {
            return Err(
                "empty --params input (send '{}' explicitly when calling with no params)"
                    .to_owned(),
            );
        }
        let parsed: Value = serde_json::from_str(source)
            .map_err(|err| format!("--params isn't valid JSON: {err}"))?;
        if exceeds_depth(&parsed, MAX_JSON_DEPTH) {
            return Err(format!(
                "params exceed maximum nesting depth of {MAX_JSON_DEPTH}"
            ));
        }
        parsed
            .as_object()
            .cloned()
            .ok_or_else(|| "--params must be a JSON object".to_owned())?
    } else {
        Map::new()
    };

    for pair in pairs {
        if let Some((key, raw_json)) = split_typed_pair(pair) {
            let value: Value = serde_json::from_str(raw_json)
                .map_err(|err| format!("-p {key}:=... isn't valid JSON: {err}"))?;
            if exceeds_depth(&value, MAX_JSON_DEPTH) {
                return Err(format!(
                    "-p {key} exceeds maximum nesting depth of {MAX_JSON_DEPTH}"
                ));
            }
            map.insert(key.to_owned(), value);
        } else if let Some((key, value)) = pair.split_once('=') {
            if key.is_empty() {
                return Err(format!("invalid parameter {pair:?}: missing key"));
            }
            map.insert(key.to_owned(), Value::String(value.to_owned()));
        } else {
            return Err(format!(
                "invalid parameter {pair:?}: expected key=value or key:=json"
            ));
        }
    }

    Ok(Value::Object(map))
}

fn split_typed_pair(pair: &str) -> Option<(&str, &str)> {
    let idx = pair.find(":=")?;
    let eq = pair.find('=');
    if eq.is_some_and(|pos| pos < idx) {
        return None;
    }
    let key = &pair[..idx];
    if key.is_empty() {
        return None;
    }
    Some((key, &pair[idx + 2..]))
}

fn exceeds_depth(value: &Value, remaining: usize) -> bool {
    match value {
        Value::Array(items) => {
            remaining == 0 || items.iter().any(|item| exceeds_depth(item, remaining - 1))
        }
        Value::Object(fields) => {
            remaining == 0
                || fields
                    .values()
                    .any(|item| exceeds_depth(item, remaining - 1))
        }
        _ => false,
    }
}

/// Escapes C0, C1, and DEL control characters so untrusted page/title strings cannot emit terminal
/// escape sequences (such as OSC 52 clipboard writes or screen clears).
pub fn sanitize_terminal_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if (code < 0x20 && ch != '\n' && ch != '\t') || (0x7F..=0x9F).contains(&code) {
            use std::fmt::Write;
            let _ = write!(out, "\\u{code:04x}");
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(target_os = "macos")]
static MCP_CREDENTIAL: std::sync::OnceLock<std::os::unix::net::UnixDatagram> =
    std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub(crate) fn pairing_fd() -> Option<i32> {
    use std::os::fd::AsRawFd;
    if let Some(reader) = MCP_CREDENTIAL.get() {
        return Some(reader.as_raw_fd());
    }
    std::env::var("BAY_CONTROL_FD")
        .ok()?
        .parse()
        .ok()
        .filter(|fd| *fd >= 3)
}

#[cfg(target_os = "macos")]
pub const LOST_PAIRING: &str = "Pairing descriptor unavailable. Start a new client with bay pair.";

/// A CLI child such as a sandboxed plugin host must not inherit our key.
/// Only the trusted browse daemon opts back in at spawn.
#[cfg(target_os = "macos")]
pub fn protect_pairing_fd() -> Result<(), &'static str> {
    if std::env::var_os("BAY_CONTROL_FD").is_none() {
        return Ok(());
    }
    let fd = pairing_fd().ok_or(LOST_PAIRING)?;
    client_key().ok_or(LOST_PAIRING)?;
    // SAFETY: fcntl validates the supplied fd. Set only the close-on-exec flag.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(LOST_PAIRING);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn client_key() -> Option<String> {
    let fd = pairing_fd()?;
    let mut secret = [0u8; 32];
    // SAFETY: recv checks the descriptor and copies at most secret.len()
    // bytes. Peeking leaves the same credential available to the next CLI.
    let n = unsafe {
        libc::recv(
            fd,
            secret.as_mut_ptr().cast(),
            secret.len(),
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if n != secret.len() as isize {
        return None;
    }
    let key = hex::encode(secret);
    crate::redact::add_secret(&key);
    Some(key)
}

// Bind the credential sent over the wire to this instance of the server.
// Replacing BayControl.sock with another process cannot harvest a usable token.
#[cfg(target_os = "macos")]
fn native_token(stream: &Stream, key: &str) -> Result<String, ControlClientError> {
    use std::os::fd::AsRawFd;
    let mut audit = [0u32; 8];
    let size = std::mem::size_of_val(&audit) as libc::socklen_t;
    let mut len = size;
    // SAFETY: the descriptor is live and audit has room for a Darwin audit_token_t.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERTOKEN,
            audit.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 || len != size {
        return Err(ControlClientError::ConnectionLost(
            "Could not verify the Bay socket peer.".into(),
        ));
    }
    let token =
        crate::browse::short_sha256_hex(format!("bay-native-v1:{audit:?}:{key}").as_bytes(), 64);
    crate::redact::add_secret(&token);
    Ok(token)
}

#[cfg(target_os = "macos")]
struct Pairing {
    client: ControlClient,
    token: String,
    code: String,
    reader: std::os::unix::net::UnixDatagram,
}

#[cfg(target_os = "macos")]
async fn request_pairing(data_dir: Option<&str>) -> Result<Pairing, ControlClientError> {
    use std::os::unix::net::UnixDatagram;
    let io_error = |error: std::io::Error| ControlClientError::Usage(error.to_string());
    let timeout = Duration::from_secs(5);
    let stream = open_stream(&socket_path(data_dir), timeout).await?;
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret)
        .map_err(|_| ControlClientError::Usage("Could not generate a pairing key.".into()))?;
    let key = hex::encode(secret);
    let token = native_token(&stream, &key)?;
    let code = crate::browse::short_sha256_hex(token.as_bytes(), 12);
    let mut client = ControlClient::from_stream(stream);
    let answer = client
        .call("pair", json!({"token": token}), timeout)
        .await?;
    if answer["code"].as_str() != Some(&code) {
        return Err(ControlClientError::ConnectionLost(
            "Bay did not confirm the pairing code.".into(),
        ));
    }
    // Only the descriptor number is visible in ps. The socket pair has no
    // filesystem name, and no program outside the child tree inherits it.
    let (reader, writer) = UnixDatagram::pair().map_err(io_error)?;
    writer.send(&secret).map_err(io_error)?;
    Ok(Pairing {
        client,
        token,
        code,
        reader,
    })
}

/// An installed stdio server starts without a terminal. Return the code as a
/// tool error, so initialization stays fast and approval never runs a queued
/// action. Only a subsequent, authenticated call can reach the browser.
#[cfg(target_os = "macos")]
pub(crate) async fn pair_mcp(data_dir: Option<&str>) -> Result<(), ControlClientError> {
    if pairing_fd().is_some() || !socket_path(data_dir).exists() {
        return Ok(());
    }
    let Pairing { code, reader, .. } = request_pairing(data_dir).await?;
    MCP_CREDENTIAL
        .set(reader)
        .map_err(|_| ControlClientError::Usage("Pairing is already in progress.".into()))?;
    Err(ControlClientError::Usage(format!(
        "Approve only code {code} in Bay Settings → Extensions & Apps within two minutes, then retry. Restart the MCP server if the request expired."
    )))
}

#[cfg(target_os = "macos")]
pub async fn pair(data_dir: Option<&str>, command: &[String]) -> Result<i32, ControlClientError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let io_error = |error: std::io::Error| ControlClientError::Usage(error.to_string());
    let timeout = Duration::from_secs(5);
    let Pairing {
        mut client,
        token,
        code,
        reader,
    } = request_pairing(data_dir).await?;
    crate::output::complain(&format!(
        "Approve only code {code} in Bay Settings → Extensions & Apps within two minutes."
    ));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        match client
            .call(
                "hello",
                json!({"protocol": PROTOCOL, "token": token}),
                timeout,
            )
            .await
        {
            Ok(_) => break,
            Err(ControlClientError::Remote { code, .. })
                if code == "pending" && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(error) => return Err(error),
        }
    }
    drop(client);

    let fd = reader.as_raw_fd();
    let mut child = if let Some((program, args)) = command.split_first() {
        let mut child = std::process::Command::new(program);
        child.args(args);
        child
    } else {
        crate::output::complain(
            "Paired shell. Run exit to leave it. Turning off terminal control revokes all keys.",
        );
        let mut shell = std::process::Command::new(
            std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into()),
        );
        shell.arg("-i");
        shell
    };
    if let Some(dir) = data_dir {
        child.env("BAY_DATA_DIR", dir);
    }
    child.env("BAY_CONTROL_FD", fd.to_string());
    // SAFETY: fcntl is async-signal-safe. Only clear CLOEXEC in this child,
    // before exec, while reader owns the descriptor.
    unsafe {
        child.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(child.status().map_err(io_error)?.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn interrupted_event_read_keeps_the_partial_frame() {
        let (stream, mut server) = Stream::pair().unwrap();
        let (reader, writer) = tokio::io::split(stream);
        let mut client = ControlClient {
            reader: BufReader::new(reader).lines(),
            writer,
            next_id: AtomicU64::new(1),
            hello: Value::Null,
        };
        server.write_all(br#"{"event":"tab."#).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(10), client.next_event())
                .await
                .is_err()
        );
        server.write_all(b"opened\"}\n").await.unwrap();
        assert_eq!(
            client.next_event().await.unwrap(),
            Some(json!({"event":"tab.opened"}))
        );
    }

    #[test]
    fn parse_call_params_merges_json_and_typed_flags() {
        let params = parse_call_params(
            Some(r#"{"a":"old","b":1}"#),
            None,
            &[
                "a=override".to_owned(),
                "limit:=20".to_owned(),
                "ids:=[\"t1\",\"t2\"]".to_owned(),
                "expr=x:=1".to_owned(),
            ],
        )
        .unwrap();
        assert_eq!(
            params,
            json!({"a": "override", "b": 1, "limit": 20, "ids": ["t1", "t2"], "expr": "x:=1"})
        );
        assert!(parse_call_params(Some("   "), None, &[]).is_err());
        assert!(parse_call_params(Some("[1,2]"), None, &[]).is_err());
        assert!(parse_call_params(None, None, &["noequals".to_owned()]).is_err());
    }

    #[test]
    fn sanitize_terminal_text_escapes_osc_and_c1_controls() {
        let hostile = "Safe\x1b]52;c;YWJj\x07\u{009B}2J\nLine 2";
        let clean = sanitize_terminal_text(hostile);
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('\x07'));
        assert!(!clean.contains('\u{009B}'));
        assert!(clean.contains("\\u001b"));
        assert!(clean.contains('\n'));
    }
}
