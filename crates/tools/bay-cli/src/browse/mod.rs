//! Persistent per-session `bay browse` daemon, warm CDP link, session state, and CLI client.
//!
//! Eliminates cold-start latency by keeping one detached daemon per `(namespace, endpoint, session,
//! build_stamp)` holding a warm CDP WebSocket, flat tab sessions, isolated worlds (`bay-browse`),
//! `@eN` ref tables, tracked mouse coordinates, and tab ownership across shell commands.

pub mod act;
pub mod batch;
pub mod cdp;
pub mod changes;
pub mod cli;
pub mod client;
pub mod daemon;
pub mod debug;
pub mod flows;
pub mod keys;
pub mod locators;
pub mod notes;
pub mod read;
pub mod render;
pub mod script_runner;
pub mod snapshot;
pub mod state;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::browsing::documents_root;
use crate::endpoint::{EndpointChoice, data_root};
use crate::version::VERSION;

pub const DAEMON_PROTOCOL: u64 = 1;
pub const DAEMON_ARG: &str = "__browse-daemon";
pub const DEFAULT_IDLE_CDP_DROP_SECS: u64 = 30;
pub const DEFAULT_IDLE_EXIT_SECS: u64 = 3600;
pub const SESSION_TABS_FILE: &str = "session-tabs.json";

/// Bootstrap configuration passed exclusively over stdin to `bay __browse-daemon`
/// (never via argv or environment variables so tokens never appear in process listings).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonConfig {
    pub protocol: u64,
    pub key: String,
    pub session: String,
    pub browse_dir: PathBuf,
    pub data_dir: Option<String>,
    pub ws: Option<String>,
    pub port: Option<i64>,
    pub idle_cdp_drop_secs: u64,
    pub idle_exit_secs: u64,
}

/// Directory storing per-session browse daemon sockets, locks, and `session-tabs.json`.
pub fn browse_dir(data_dir: Option<&str>) -> PathBuf {
    documents_root(&data_root(data_dir)).join("Browse")
}

/// Held while this process looks at or changes its working folder, which all threads share.
static WORKING_FOLDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `use_socket` with a path to the socket `name` in `dir`. A socket address holds about 100 bytes, so for a longer
/// path it is the bare name, with `dir` as the working folder meanwhile.
#[cfg(unix)]
fn with_socket_path<T>(
    dir: &Path,
    name: &str,
    use_socket: impl FnOnce(&Path) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let path = dir.join(name);
    if std::os::unix::net::SocketAddr::from_pathname(&path).is_ok() {
        return use_socket(&path);
    }
    let _guard = WORKING_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = std::env::current_dir();
    std::env::set_current_dir(dir)?;
    let result = use_socket(Path::new(name));
    if let Ok(previous) = previous {
        let _ = std::env::set_current_dir(previous);
    }
    result
}

/// Derives the default session name from the caller's current working directory when `--session`
/// is not explicitly supplied.
pub fn resolve_session_name(explicit: Option<&str>) -> String {
    if let Some(name) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_owned();
    }
    if let Ok(env_name) = std::env::var("BAY_SESSION")
        && !env_name.trim().is_empty()
    {
        return env_name.trim().to_owned();
    }
    let _guard = WORKING_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok().or(Some(p)))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "default".to_owned());
    let hash = short_sha256_hex(cwd.as_bytes(), 12);
    format!("cwd-{hash}")
}

/// Computes the deterministic 16-hex-char daemon key from `(namespace, endpoint, session, build_stamp)`.
pub fn daemon_key(choice: &EndpointChoice, session: &str) -> String {
    let endpoint_id = if let Some(ws) = choice.ws.as_deref() {
        format!("ws:{ws}")
    } else if let Some(port) = choice.port {
        format!("port:{port}")
    } else if let Ok(env_ws) = std::env::var("BAY_CDP_URL")
        && !env_ws.is_empty()
    {
        format!("env:{env_ws}")
    } else {
        format!("dir:{}", data_root(choice.data_dir.as_deref()).display())
    };
    let build_stamp = format!("{VERSION}:{}", std::env::consts::ARCH);
    let material =
        format!("bay-browse-v{DAEMON_PROTOCOL}\0{endpoint_id}\0{session}\0{build_stamp}");
    #[cfg(target_os = "macos")]
    let material = match daemon_token() {
        Some(token) => format!("{material}\0{token}"),
        None => material,
    };
    short_sha256_hex(material.as_bytes(), 16)
}

/// Creates `<data-dir>/Browse` with owner-only `0700` permissions on Unix.
pub fn ensure_private_browse_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't create {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("couldn't set 0700 on {}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Compact pure-Rust SHA-256 (FIPS 180-4) returning the first `hex_len` lowercase hex chars.
pub fn short_sha256_hex(data: &[u8], hex_len: usize) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (dst, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *dst = dst.wrapping_add(add);
        }
    }
    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex.truncate(hex_len.min(64));
    hex
}

// A warm daemon holds the approved WebSocket. Knowing its socket name must
// never be enough to use it, and it never needs the native wire token here.
#[cfg(unix)]
pub(super) fn daemon_token() -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(key) = crate::control_client::client_key() {
        return Some(short_sha256_hex(
            format!("bay-browse-v1:{key}").as_bytes(),
            64,
        ));
    }
    None
}
