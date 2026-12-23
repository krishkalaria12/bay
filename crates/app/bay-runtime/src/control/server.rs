//! Blocking standard-library local IPC server for `BayControl.sock`.
//!
//! Runs on a dedicated OS thread with zero async-runtime dependencies (`tokio` stays out of
//! `bay-runtime`). Verified requests are forwarded over `async_channel` to the desktop app's
//! main thread, which replies through a one-shot `async_channel::Sender<Value>`.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::peer::PeerIdentity;
use super::protocol::{ControlError, MAX_LINE_BYTES, Request, parse_request, reply_err};

pub const MAX_CONNECTIONS: usize = 16;
pub const IDLE_READ_TIMEOUT: Duration = Duration::from_secs(60);
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(45);

pub type ControlSender = async_channel::Sender<ControlEvent>;
pub type ControlReceiver = async_channel::Receiver<ControlEvent>;
pub type ControlReply = async_channel::Sender<Value>;

/// Creates the unbounded event channel connecting `ControlServer` to the app's main thread.
pub fn channel() -> (ControlSender, ControlReceiver) {
    async_channel::unbounded()
}

/// A single validated control request awaiting dispatch on the desktop app's main thread.
pub struct InboundRequest {
    pub connection_id: u64,
    pub peer: PeerIdentity,
    pub request: Request,
    pub reply: ControlReply,
}

/// Lifecycle notifications emitted by the control socket server.
pub enum ControlEvent {
    Request(Box<InboundRequest>),
    Disconnected(u64),
}

#[cfg(unix)]
type OpenStreams = Arc<Mutex<HashMap<u64, std::os::unix::net::UnixStream>>>;
#[cfg(not(unix))]
type OpenStreams = Arc<Mutex<HashMap<u64, std::net::TcpStream>>>;
type Subscribers = Arc<Mutex<HashSet<u64>>>;

/// Handle to a running native control server. Dropping it stops the listener, closes active
/// client sockets, and removes the socket file (if its inode still matches).
pub struct ControlServer {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    open: OpenStreams,
    subscribers: Subscribers,
    #[cfg(unix)]
    socket_identity: Option<(u64, u64)>,
    #[cfg(unix)]
    wake: Option<std::os::unix::net::UnixStream>,
    #[cfg(unix)]
    _lock: std::fs::File,
    #[cfg(not(unix))]
    addr: Option<std::net::SocketAddr>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ControlServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlServer")
            .field("path", &self.path)
            .finish()
    }
}

impl ControlServer {
    /// Starts listening at `socket_path` (inside Bay's data directory) and forwards requests to `tx`.
    pub fn start(
        socket_path: PathBuf,
        tx: async_channel::Sender<ControlEvent>,
    ) -> io::Result<Self> {
        #[cfg(unix)]
        {
            unix_impl::start(socket_path, tx)
        }
        #[cfg(not(unix))]
        {
            tcp_impl::start(socket_path, tx)
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Marks `connection_id` as an event subscriber so idle read timeouts keep the stream open.
    pub fn mark_subscriber(&self, connection_id: u64) {
        if let Ok(mut guard) = self.subscribers.lock() {
            guard.insert(connection_id);
        }
    }

    /// Pushes one NDJSON event frame directly to a connected subscriber. Returns `false` if the
    /// connection is gone or writing failed.
    pub fn push_frame(&self, connection_id: u64, frame: &Value) -> bool {
        let Ok(mut encoded) = serde_json::to_vec(frame) else {
            return false;
        };
        encoded.push(b'\n');
        let stream_clone = self
            .open
            .lock()
            .ok()
            .and_then(|guard| guard.get(&connection_id).and_then(|s| s.try_clone().ok()));
        let Some(mut stream) = stream_clone else {
            return false;
        };
        stream.write_all(&encoded).is_ok() && stream.flush().is_ok()
    }

    /// Forcefully disconnects one client connection (e.g. after revocation).
    pub fn disconnect(&self, connection_id: u64) {
        if let Ok(mut subs) = self.subscribers.lock() {
            subs.remove(&connection_id);
        }
        if let Ok(mut guard) = self.open.lock()
            && let Some(stream) = guard.remove(&connection_id)
        {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Stops the server and disconnects every active client immediately.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        #[cfg(unix)]
        if let Some(mut wake) = self.wake.take() {
            let _ = wake.write_all(&[1]);
        }
        #[cfg(not(unix))]
        if let Some(addr) = self.addr.take() {
            let _ = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(50));
        }
        if let Ok(mut guard) = self.open.lock() {
            for (_, stream) in guard.drain() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        #[cfg(unix)]
        unix_impl::cleanup_socket(&self.path, self.socket_identity);
        #[cfg(not(unix))]
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Shared per-connection NDJSON request/reply loop used by both Unix and Windows transports.
#[allow(clippy::too_many_arguments)]
fn serve_stream<S>(
    connection_id: u64,
    peer: PeerIdentity,
    stream: S,
    tx: async_channel::Sender<ControlEvent>,
    stop: Arc<AtomicBool>,
    open: OpenStreams,
    subscribers: Subscribers,
    active_count: Arc<AtomicUsize>,
) where
    S: io::Read + io::Write,
{
    let mut reader = BufReader::new(stream);
    let mut line_buf: Vec<u8> = Vec::new();
    while !stop.load(Ordering::Acquire) {
        line_buf.clear();
        let read = read_bounded_line(&mut reader, &mut line_buf, MAX_LINE_BYTES + 2);
        match read {
            Ok(0) => break, // EOF
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                let is_sub = subscribers
                    .lock()
                    .ok()
                    .is_some_and(|s| s.contains(&connection_id));
                if is_sub {
                    continue;
                }
                break;
            }
            Err(_) => break,
        }
        while matches!(line_buf.last(), Some(b'\n' | b'\r')) {
            line_buf.pop();
        }
        if line_buf.is_empty() {
            continue;
        }
        let response = match parse_request(&line_buf) {
            Err((id, err)) => reply_err(id, err),
            Ok(request) => {
                let req_id = request.id.clone();
                let (reply_tx, reply_rx) = async_channel::bounded::<Value>(1);
                let inbound = Box::new(InboundRequest {
                    connection_id,
                    peer: peer.clone(),
                    request,
                    reply: reply_tx,
                });
                if tx.send_blocking(ControlEvent::Request(inbound)).is_err() {
                    break;
                }
                match recv_with_timeout(&reply_rx, REPLY_TIMEOUT, &stop) {
                    Some(val) => val,
                    None if stop.load(Ordering::Acquire) => break,
                    None => reply_err(
                        req_id,
                        ControlError::new(
                            "timeout",
                            "Bay didn't answer in time; the request may still run.",
                        ),
                    ),
                }
            }
        };
        let Ok(mut encoded) = serde_json::to_vec(&response) else {
            break;
        };
        encoded.push(b'\n');
        let writer = reader.get_mut();
        if writer.write_all(&encoded).is_err() || writer.flush().is_err() {
            break;
        }
    }
    let _ = tx.send_blocking(ControlEvent::Disconnected(connection_id));
    if let Ok(mut subs) = subscribers.lock() {
        subs.remove(&connection_id);
    }
    if let Ok(mut guard) = open.lock() {
        guard.remove(&connection_id);
    }
    active_count.fetch_sub(1, Ordering::AcqRel);
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<usize> {
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(total);
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            let to_copy = take.min(max_bytes.saturating_sub(total));
            buf.extend_from_slice(&available[..to_copy]);
            reader.consume(take);
            total += take;
            return Ok(total);
        }
        let len = available.len();
        if total + len > max_bytes {
            // Drain until newline or EOF, then let `parse_request` reject the oversized line.
            let space = max_bytes.saturating_sub(total);
            buf.extend_from_slice(&available[..space]);
            reader.consume(len);
            total += len;
            if buf.len() >= max_bytes {
                return Ok(total);
            }
        } else {
            buf.extend_from_slice(available);
            reader.consume(len);
            total += len;
        }
    }
}

/// How often a waiting connection looks whether the server stopped.
const STOP_CHECK: Duration = Duration::from_millis(50);

/// Wakes the connection thread that waits for a reply.
struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Waits for the app's answer, and gets it the moment it's sent. `None` after `timeout`, or once the server stops.
pub(super) fn recv_with_timeout(
    rx: &async_channel::Receiver<Value>,
    timeout: Duration,
    stop: &AtomicBool,
) -> Option<Value> {
    let deadline = Instant::now() + timeout;
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut answer = std::pin::pin!(rx.recv());
    loop {
        if let Poll::Ready(received) = answer.as_mut().poll(&mut context) {
            return received.ok();
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if stop.load(Ordering::Acquire) || remaining.is_zero() {
            return None;
        }
        std::thread::park_timeout(remaining.min(STOP_CHECK));
    }
}

/// Whether the program at the other end is Bay's own command. A signed Bay goes by the signature alone, so the command
/// it installed outside the app counts and a program that only sits in the app's folder doesn't.
#[cfg(unix)]
fn is_ours(code: Option<&super::code::CodeIdentity>, executable: Option<&Path>) -> bool {
    #[cfg(target_os = "macos")]
    if super::code::own().team.is_some() {
        return code.is_some_and(|code| code.is_ours(super::code::own()));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = code;
    is_bundled_bay_cli(executable)
}

/// Checks whether an executable path belongs to Bay's own bundled `bay` CLI binary or current
/// test binary (under `cfg(test)`).
#[cfg(unix)]
fn is_bundled_bay_cli(executable: Option<&Path>) -> bool {
    let Some(exe) = executable else {
        return false;
    };
    let Ok(canonical_peer) = std::fs::canonicalize(exe) else {
        return false;
    };
    let Ok(current) = std::env::current_exe().and_then(std::fs::canonicalize) else {
        return false;
    };
    if canonical_peer == current {
        return true;
    }
    let name = canonical_peer
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name != "bay" && name != "bay.exe" {
        return false;
    }
    // Accept `bay` bundled alongside Bay's desktop executable (Resources/cli/bay or same folder).
    if let Some(app_dir) = current.parent()
        && canonical_peer.starts_with(app_dir)
    {
        return true;
    }
    if let Some(contents_dir) = current.parent().and_then(Path::parent)
        && canonical_peer.starts_with(contents_dir)
    {
        return true;
    }
    false
}

#[cfg(unix)]
mod unix_impl {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    pub(super) fn start(
        socket_path: PathBuf,
        tx: async_channel::Sender<ControlEvent>,
    ) -> io::Result<ControlServer> {
        let parent = socket_path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "socket path has no parent")
        })?;
        ensure_private_dir(parent)?;

        let lock_path = parent.join("BayControl.lock");
        let lock_file = acquire_lock(&lock_path)?;

        // Bind inside a private 0700 temp dir and rename into place so no other user can race
        // permissions on the socket file.
        let (listener, socket_identity) = bind_private_socket(parent, &socket_path)?;
        listener.set_nonblocking(true)?;

        let (wake, woken) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;

        let stop = Arc::new(AtomicBool::new(false));
        let open: OpenStreams = Arc::new(Mutex::new(HashMap::new()));
        let subscribers: Subscribers = Arc::new(Mutex::new(HashSet::new()));
        let stop_clone = Arc::clone(&stop);
        let open_clone = Arc::clone(&open);
        let subs_clone = Arc::clone(&subscribers);

        let thread = std::thread::Builder::new()
            .name("bay-control-sock".into())
            .spawn(move || accept_loop(listener, woken, tx, stop_clone, open_clone, subs_clone))?;

        Ok(ControlServer {
            path: socket_path,
            stop,
            open,
            subscribers,
            socket_identity: Some(socket_identity),
            wake: Some(wake),
            _lock: lock_file,
            thread: Some(thread),
        })
    }

    pub(super) fn cleanup_socket(path: &Path, expected_identity: Option<(u64, u64)>) {
        let Some((dev, ino)) = expected_identity else {
            return;
        };
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.dev() == dev
            && meta.ino() == ino
        {
            let _ = std::fs::remove_file(path);
        }
    }

    fn ensure_private_dir(dir: &Path) -> io::Result<()> {
        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "control socket directory must be a real directory",
            ));
        }
        // SAFETY: `geteuid` has no preconditions.
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "control socket directory is not owned by the current user",
            ));
        }
        Ok(())
    }

    fn acquire_lock(lock_path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(lock_path)?;
        // SAFETY: `file` is a valid open descriptor; exclusive non-blocking flock.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another Bay control server already holds BayControl.lock",
            ));
        }
        Ok(file)
    }

    fn bind_private_socket(
        parent: &Path,
        final_path: &Path,
    ) -> io::Result<(UnixListener, (u64, u64))> {
        // Under the exclusive lock, any leftover socket file at `final_path` is stale.
        if let Ok(meta) = std::fs::symlink_metadata(final_path)
            && !meta.is_dir()
        {
            let _ = std::fs::remove_file(final_path);
        }
        let pid = std::process::id();
        let bind_dir = parent.join(format!(".bay-ctrl-{pid}"));
        let _ = std::fs::remove_dir_all(&bind_dir);
        std::fs::create_dir(&bind_dir)?;
        std::fs::set_permissions(&bind_dir, std::fs::Permissions::from_mode(0o700))?;
        let tmp_sock = bind_dir.join("s");
        let bind_result = UnixListener::bind(&tmp_sock);
        let listener = match bind_result {
            Ok(listener) => listener,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&bind_dir);
                return Err(err);
            }
        };
        if let Err(err) =
            std::fs::set_permissions(&tmp_sock, std::fs::Permissions::from_mode(0o600))
                .and_then(|()| std::fs::rename(&tmp_sock, final_path))
        {
            let _ = std::fs::remove_dir_all(&bind_dir);
            return Err(err);
        }
        let _ = std::fs::remove_dir(&bind_dir);
        let meta = std::fs::symlink_metadata(final_path)?;
        Ok((listener, (meta.dev(), meta.ino())))
    }

    fn accept_loop(
        listener: UnixListener,
        woken: UnixStream,
        tx: async_channel::Sender<ControlEvent>,
        stop: Arc<AtomicBool>,
        open: OpenStreams,
        subscribers: Subscribers,
    ) {
        let next_conn = AtomicU64::new(1);
        let active_count = Arc::new(AtomicUsize::new(0));
        let mut fds = [
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: woken.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];

        while !stop.load(Ordering::Acquire) {
            fds[0].revents = 0;
            fds[1].revents = 0;
            // SAFETY: `fds` points to 2 valid `pollfd` entries with open file descriptors.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 250) };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if ready == 0 || fds[1].revents != 0 {
                continue;
            }
            if fds[0].revents & libc::POLLIN == 0 {
                continue;
            }
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let Some(peer) = verify_peer(&stream) else {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            continue;
                        };
                        if active_count.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            continue;
                        }
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(IDLE_READ_TIMEOUT));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                        let conn_id = next_conn.fetch_add(1, Ordering::AcqRel);
                        if let Ok(cloned) = stream.try_clone()
                            && let Ok(mut guard) = open.lock()
                        {
                            guard.insert(conn_id, cloned);
                        }
                        active_count.fetch_add(1, Ordering::AcqRel);
                        let tx = tx.clone();
                        let stop = Arc::clone(&stop);
                        let open = Arc::clone(&open);
                        let subs = Arc::clone(&subscribers);
                        let active = Arc::clone(&active_count);
                        let _ = std::thread::Builder::new()
                            .name(format!("bay-ctrl-{conn_id}"))
                            .spawn(move || {
                                serve_stream(conn_id, peer, stream, tx, stop, open, subs, active);
                            });
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
    }

    fn verify_peer(stream: &UnixStream) -> Option<PeerIdentity> {
        // SAFETY: `geteuid` has no preconditions.
        let expected_uid = unsafe { libc::geteuid() };
        let (uid, pid) = peer_credentials(stream)?;
        if uid != expected_uid {
            return None;
        }
        let executable = pid.and_then(executable_for_pid);
        #[cfg(target_os = "macos")]
        let code = crate::control::code::peer(stream);
        #[cfg(not(target_os = "macos"))]
        let code = None;
        let ours = is_ours(code.as_ref(), executable.as_deref());
        let mut peer = PeerIdentity::from_process(pid.unwrap_or(0), Some(uid), executable, ours);
        peer.code = code;
        Some(peer)
    }

    #[cfg(target_os = "macos")]
    fn peer_credentials(stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        let fd = stream.as_raw_fd();
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        // SAFETY: `getpeereid` writes into valid stack variables for an open Unix socket.
        if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } != 0 {
            return None;
        }
        let mut pid: libc::pid_t = 0;
        let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
        // SAFETY: `LOCAL_PEERPID` reads a `pid_t` into `pid` of size `len`.
        let got_pid = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERPID,
                (&mut pid as *mut libc::pid_t).cast(),
                &mut len,
            )
        } == 0
            && pid > 0;
        Some((uid, got_pid.then_some(pid as u32)))
    }

    #[cfg(target_os = "macos")]
    fn executable_for_pid(pid: u32) -> Option<PathBuf> {
        unsafe extern "C" {
            fn proc_pidpath(
                pid: libc::c_int,
                buffer: *mut libc::c_void,
                buffersize: u32,
            ) -> libc::c_int;
        }
        let mut buf = [0u8; 4096];
        // SAFETY: `buf` is a writable stack buffer of length `buf.len()`.
        let len = unsafe {
            proc_pidpath(
                pid as libc::c_int,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
            )
        };
        if len <= 0 {
            return None;
        }
        let path = std::str::from_utf8(&buf[..len as usize]).ok()?;
        Some(PathBuf::from(path))
    }

    #[cfg(target_os = "linux")]
    fn peer_credentials(stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        let fd = stream.as_raw_fd();
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `SO_PEERCRED` reads a `ucred` into `cred` of size `len`.
        if unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        } != 0
        {
            return None;
        }
        let pid = (cred.pid > 0).then_some(cred.pid as u32);
        Some((cred.uid, pid))
    }

    #[cfg(target_os = "linux")]
    fn executable_for_pid(pid: u32) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn peer_credentials(_stream: &UnixStream) -> Option<(u32, Option<u32>)> {
        None
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn executable_for_pid(_pid: u32) -> Option<PathBuf> {
        None
    }
}

#[cfg(not(unix))]
mod tcp_impl {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    pub(super) fn start(
        descriptor_path: PathBuf,
        tx: async_channel::Sender<ControlEvent>,
    ) -> io::Result<ControlServer> {
        if let Some(parent) = descriptor_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|err| io::Error::other(format!("random token failed: {err}")))?;
        let token =
            base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, secret);
        let descriptor = serde_json::json!({
            "port": addr.port(),
            "token": token,
            "pid": std::process::id(),
        });
        std::fs::write(&descriptor_path, descriptor.to_string())?;

        let stop = Arc::new(AtomicBool::new(false));
        let open: OpenStreams = Arc::new(Mutex::new(HashMap::new()));
        let subscribers: Subscribers = Arc::new(Mutex::new(HashSet::new()));
        let stop_clone = Arc::clone(&stop);
        let open_clone = Arc::clone(&open);
        let subs_clone = Arc::clone(&subscribers);
        let expected_token = token;
        let thread = std::thread::Builder::new()
            .name("bay-control-tcp".into())
            .spawn(move || {
                accept_loop(
                    listener,
                    expected_token,
                    tx,
                    stop_clone,
                    open_clone,
                    subs_clone,
                );
            })?;

        Ok(ControlServer {
            path: descriptor_path,
            stop,
            open,
            subscribers,
            addr: Some(addr),
            thread: Some(thread),
        })
    }

    fn accept_loop(
        listener: TcpListener,
        expected_token: String,
        tx: async_channel::Sender<ControlEvent>,
        stop: Arc<AtomicBool>,
        open: OpenStreams,
        subscribers: Subscribers,
    ) {
        let next_conn = AtomicU64::new(1);
        let active_count = Arc::new(AtomicUsize::new(0));
        while !stop.load(Ordering::Acquire) {
            let Ok((stream, _)) = listener.accept() else {
                break;
            };
            if stop.load(Ordering::Acquire)
                || active_count.load(Ordering::Acquire) >= MAX_CONNECTIONS
            {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                continue;
            }
            let _ = stream.set_read_timeout(Some(IDLE_READ_TIMEOUT));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
            let conn_id = next_conn.fetch_add(1, Ordering::AcqRel);
            if let Ok(cloned) = stream.try_clone()
                && let Ok(mut guard) = open.lock()
            {
                guard.insert(conn_id, cloned);
            }
            active_count.fetch_add(1, Ordering::AcqRel);
            let tx = tx.clone();
            let stop = Arc::clone(&stop);
            let open = Arc::clone(&open);
            let subs = Arc::clone(&subscribers);
            let active = Arc::clone(&active_count);
            let token = expected_token.clone();
            let _ = std::thread::Builder::new()
                .name(format!("bay-ctrl-{conn_id}"))
                .spawn(move || {
                    serve_authenticated_tcp(conn_id, stream, &token, tx, stop, open, subs, active);
                });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn serve_authenticated_tcp(
        conn_id: u64,
        stream: TcpStream,
        expected_token: &str,
        tx: async_channel::Sender<ControlEvent>,
        stop: Arc<AtomicBool>,
        open: OpenStreams,
        subscribers: Subscribers,
        active: Arc<AtomicUsize>,
    ) {
        // First line must be `AUTH <token>\n` before NDJSON requests start.
        let mut reader = BufReader::new(stream.try_clone().unwrap_or_else(|_| {
            // Unreachable for an accepted socket, fallback handled below.
            panic!("cloned tcp stream")
        }));
        let mut auth_line = Vec::new();
        let ok = read_bounded_line(&mut reader, &mut auth_line, 2048)
            .ok()
            .and_then(|_| std::str::from_utf8(&auth_line).ok())
            .and_then(|line| {
                line.trim_end_matches(&['\r', '\n'][..])
                    .strip_prefix("AUTH ")
            })
            .is_some_and(|given| constant_time_eq(given.as_bytes(), expected_token.as_bytes()));
        if !ok {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            if let Ok(mut guard) = open.lock() {
                guard.remove(&conn_id);
            }
            active.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let peer = PeerIdentity::from_process(0, None, None, true);
        serve_stream(conn_id, peer, stream, tx, stop, open, subscribers, active);
    }

    fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }
}
