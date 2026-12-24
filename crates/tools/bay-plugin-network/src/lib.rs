//! One broker per stream. The parent sends a validated request, never JS.
//! Errors use fixed messages so URLs, bodies and headers stay out of diagnostics.
use base64::{Engine, engine::general_purpose::STANDARD};
use bay_plugins::{
    network::{CHUNK, MAX_FRAME, MAX_RESPONSE, Open, decode},
    protocol::{self, FetchInit},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc::{self, Receiver},
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

type Result<T> = std::result::Result<T, &'static str>;
type Writes = Receiver<(Vec<u8>, bool)>;

fn frame(input: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    input
        .take(MAX_FRAME)
        .read_until(b'\n', &mut line)
        .map_err(|_| "Network input closed")?;
    if !line.ends_with(b"\n") {
        return Err("Network input closed");
    }
    Ok(line)
}

fn emit(event: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, &event).map_err(|_| "Network output closed")?;
    out.write_all(b"\n")
        .and_then(|_| out.flush())
        .map_err(|_| "Network output closed")
}

pub fn serve() -> Result<()> {
    let open: Open = serde_json::from_slice(&frame(&mut io::stdin().lock())?)
        .map_err(|_| "Invalid network request")?;
    let (tx, rx) = mpsc::channel(2);
    // EOF on the private control pipe also tears down an idle socket after a parent crash.
    std::thread::Builder::new()
        .name("network-control".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            while let Ok(line) = frame(&mut input) {
                let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                    break;
                };
                let Some(data) = msg["data"].as_str() else {
                    break;
                };
                let Ok(bytes) = decode(data) else {
                    break;
                };
                if tx.blocking_send((bytes, msg["text"] == true)).is_err() {
                    return;
                }
            }
            std::process::exit(0);
        })
        .map_err(|_| "Network control unavailable")?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Network unavailable")?;
    let result = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(300), run(open, rx))
            .await
            .unwrap_or(Err("Network stream timed out"))
    });
    match result {
        Ok(()) => emit(json!({"done":true})),
        Err(error) => emit(json!({"error":error})),
    }
}

async fn run(open: Open, rx: Writes) -> Result<()> {
    match open {
        Open::Fetch {
            url,
            method,
            headers,
            data,
            hosts,
        } => {
            fetch(
                url,
                FetchInit {
                    method,
                    headers,
                    body: data,
                },
                hosts,
            )
            .await
        }
        Open::WebSocket(url) => websocket(url, rx).await,
        Open::Tcp(addr) => {
            socket(
                tokio::net::TcpStream::connect(addr)
                    .await
                    .map_err(|_| "TCP connection failed")?,
                rx,
            )
            .await
        }
        #[cfg(unix)]
        Open::Local(path) => {
            let canonical = std::fs::canonicalize(&path).map_err(|_| "Local socket unavailable")?;
            if canonical.as_os_str() != std::ffi::OsStr::new(&path) {
                return Err("Local sockets require canonical paths");
            }
            socket(
                tokio::net::UnixStream::connect(path)
                    .await
                    .map_err(|_| "Local socket connection failed")?,
                rx,
            )
            .await
        }
        #[cfg(windows)]
        Open::Local(path) => {
            let name = path
                .strip_prefix(r"\\.\pipe\")
                .filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']))
                .ok_or("Invalid local pipe name")?;
            let pipe = tokio::net::windows::named_pipe::ClientOptions::new()
                .open(format!(r"\\.\pipe\{name}"))
                .map_err(|_| "Local pipe connection failed")?;
            socket(pipe, rx).await
        }
    }
}

async fn fetch(mut url: String, mut init: FetchInit, hosts: Vec<String>) -> Result<()> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "Fetch unavailable")?;
    for hop in 0..=5 {
        if !protocol::host_allowed(&hosts, &url) {
            return Err("Fetch origin denied");
        }
        let method = reqwest::Method::from_bytes(init.method.as_bytes())
            .map_err(|_| "Invalid HTTP method")?;
        let mut request = client.request(method, &url);
        for (name, value) in &init.headers {
            request = request.header(name, value);
        }
        if let Some(body) = &init.body {
            request = request.body(decode(body).map_err(|_| "Invalid fetch data")?);
        }
        let mut response = request.send().await.map_err(|_| "Fetch failed")?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = response.headers().get(reqwest::header::LOCATION)
        {
            if hop == 5 {
                return Err("Too many redirects");
            }
            let (next, mut next_init) = protocol::redirect(
                &hosts,
                &url,
                status.into(),
                location.to_str().map_err(|_| "Invalid redirect")?,
                &init,
            )
            .map_err(|_| "Redirect denied")?;
            if protocol::web_origin(&next) != protocol::web_origin(&url) {
                // Custom headers and replayed POST bodies can contain credentials too.
                if next_init.body.is_some() {
                    return Err("Cross-origin body replay denied");
                }
                next_init.headers.clear();
            }
            url = next;
            init = next_init;
            continue;
        }
        if response.content_length().is_some_and(|n| n > MAX_RESPONSE) {
            return Err("Response too large");
        }
        emit(json!({"status":status,"url":url}))?;
        let mut remaining = MAX_RESPONSE;
        while let Some(bytes) = response.chunk().await.map_err(|_| "Fetch stream failed")? {
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or("Response too large")?;
            for part in bytes.chunks(CHUNK) {
                emit(json!({"data":STANDARD.encode(part)}))?;
            }
        }
        return Ok(());
    }
    Err("Too many redirects")
}

async fn socket(mut stream: impl AsyncRead + AsyncWrite + Unpin, mut rx: Writes) -> Result<()> {
    let mut buf = vec![0; CHUNK];
    loop {
        tokio::select! {
            read = stream.read(&mut buf) => {
                let n = read.map_err(|_| "Socket read failed")?;
                if n == 0 { return Ok(()); }
                emit(json!({"data": STANDARD.encode(&buf[..n])}))?;
            }
            item = rx.recv() => {
                let Some((bytes, _)) = item else { return Ok(()); };
                stream.write_all(&bytes).await.map_err(|_| "Socket write failed")?;
            }
        }
    }
}

async fn websocket(url: String, mut rx: Writes) -> Result<()> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(CHUNK))
        .max_frame_size(Some(CHUNK))
        .write_buffer_size(0)
        .max_write_buffer_size(2 * CHUNK);
    // The async handshake rejects redirects instead of following them.
    let (mut ws, _) = connect_async_with_config(url, Some(config), true)
        .await
        .map_err(|_| "WebSocket handshake failed")?;
    loop {
        tokio::select! {
            msg = ws.next() => {
                let Some(msg) = msg else { return Ok(()); };
                let msg = msg.map_err(|_| "Invalid or oversized WebSocket frame")?;
                if msg.is_close() { return Ok(()); }
                if msg.is_text() || msg.is_binary() {
                    let text = msg.is_text();
                    emit(json!({"data": STANDARD.encode(msg.into_data()), "text": text}))?;
                }
            }
            item = rx.recv() => {
                let Some((bytes, text)) = item else { return Ok(()); };
                let msg = if text {
                    Message::text(String::from_utf8(bytes).map_err(|_| "Invalid UTF-8")?)
                } else {
                    Message::binary(bytes)
                };
                ws.send(msg).await.map_err(|_| "WebSocket send failed")?;
            }
        }
    }
}
