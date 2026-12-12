//! An unpacked extension can survive a crash. Its worker must get a signature
//! over a fresh nonce from this process before using any bundled asset. Nothing
//! received here is forwarded to the plugin or dispatched as a browser command.
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) struct Lease {
    pub config: Value,
    address: SocketAddr,
    client: Arc<OnceLock<String>>,
    revoked: Arc<AtomicBool>,
}

impl Lease {
    pub fn new(active: impl Fn() -> bool + Send + 'static) -> Result<Self, String> {
        let mut entropy = [0; 48];
        getrandom::fill(&mut entropy).map_err(|e| e.to_string())?;
        let key = SigningKey::from_bytes(entropy.first_chunk().unwrap());
        let path = format!("/lease/{}/", URL_SAFE_NO_PAD.encode(&entropy[32..]));
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let client = Arc::new(OnceLock::<String>::new());
        let revoked = Arc::new(AtomicBool::new(false));
        let lease = Self {
            config: json!({"url":format!("http://{address}{path}"),"key":STANDARD.encode(key.verifying_key().to_bytes())}),
            address,
            client: client.clone(),
            revoked: revoked.clone(),
        };
        std::thread::Builder::new().name("page-lease".into()).spawn(move || {
            while !revoked.load(Ordering::Acquire) {
                let Ok((mut stream,_)) = listener.accept() else { break };
                if revoked.load(Ordering::Acquire) { break; }
                let Some(origin) = client.get() else { continue };
                let Some(nonce) = request(&mut stream, origin, &path) else { continue };
                if !active() || revoked.load(Ordering::Acquire) { continue; }
                let signature = STANDARD.encode(key.sign(nonce.as_bytes()).to_bytes());
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                let _ = write!(stream,"HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: {origin}\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{signature}",signature.len());
            }
        }).map_err(|e|e.to_string())?;
        Ok(lease)
    }

    pub fn arm(&self, id: &str) -> bool {
        id.len() == 32
            && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
            && self.client.set(format!("chrome-extension://{id}")).is_ok()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
        // Wake the idle listener. A busy listener checks revocation before replying.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(5));
    }
}

fn request(stream: &mut TcpStream, origin: &str, path: &str) -> Option<String> {
    let mut buf = [0; 8192];
    let mut n = 0;
    let until = Instant::now() + Duration::from_millis(150);
    while !buf[..n].ends_with(b"\r\n\r\n") {
        stream
            .set_read_timeout(Some(until.checked_duration_since(Instant::now())?))
            .ok()?;
        let len = stream.read(&mut buf[n..]).ok()?;
        if len == 0 {
            return None;
        }
        n += len;
    }
    let mut lines = std::str::from_utf8(&buf[..n]).ok()?.lines();
    let nonce = lines
        .next()?
        .strip_prefix("POST ")?
        .strip_prefix(path)?
        .strip_suffix(" HTTP/1.1")?;
    let mut origins = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("origin"));
    (nonce.len() == 32
        && nonce.bytes().all(|b| b.is_ascii_hexdigit())
        && origins.next()?.1.trim() == origin
        && origins.next().is_none())
    .then(|| nonce.to_owned())
}
