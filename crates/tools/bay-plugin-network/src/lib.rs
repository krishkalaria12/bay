//! One persistent broker per plugin generation, multiplexing concurrent streams
//! over stdin/stdout NDJSON. The parent sends validated requests, never JS.
//! Errors use fixed messages so URLs, bodies and headers stay out of diagnostics.
use base64::{Engine, engine::general_purpose::STANDARD};
use bay_plugins::{
    network::{
        BrokerEvent, CHUNK, Command, MAX_FRAME, MAX_RESPONSE, MAX_SOCKETS, MAX_STREAMS, Open,
        STREAM_WINDOW, WRITE_QUEUE, decode,
    },
    protocol::{self, FetchInit},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufWriter, Read, Write},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{
        OnceCell, Semaphore,
        mpsc::{self, Receiver, Sender},
    },
    task::JoinHandle,
};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

type Result<T> = std::result::Result<T, &'static str>;
type Writes = Receiver<(Vec<u8>, bool)>;

enum Input {
    Command(Command),
    Invalid,
}

#[derive(Clone)]
struct Emitter {
    id: u64,
    credits: Arc<Semaphore>,
    out: Sender<Vec<u8>>,
}

impl Emitter {
    async fn send_frame(&self, event: &BrokerEvent) -> Result<()> {
        let mut buf = serde_json::to_vec(event).map_err(|_| "Network output closed")?;
        buf.push(b'\n');
        self.out
            .send(buf)
            .await
            .map_err(|_| "Network output closed")
    }

    async fn emit(&self, payload: Value) -> Result<()> {
        let permit = self
            .credits
            .acquire()
            .await
            .map_err(|_| "Network output closed")?;
        permit.forget();
        self.send_event(payload).await
    }

    /// Sends an event without waiting for a credit: a stream's last one always gets through.
    async fn send_event(&self, payload: Value) -> Result<()> {
        self.send_frame(&BrokerEvent::Event {
            id: self.id,
            payload,
        })
        .await
    }

    async fn emit_write_ack(&self) -> Result<()> {
        self.send_frame(&BrokerEvent::WriteAck { id: self.id })
            .await
    }
}

struct ActiveStream {
    task: JoinHandle<()>,
    writes: Option<Sender<(Vec<u8>, bool)>>,
    credits: Arc<Semaphore>,
    emitter: Emitter,
    is_socket: bool,
}

fn read_frame(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let n = input.take(MAX_FRAME).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if !line.ends_with(b"\n") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Network frame too large",
        ));
    }
    Ok(Some(line))
}

pub fn serve() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Network unavailable")?;

    let (cmd_tx, cmd_rx) = mpsc::channel::<Input>(128);
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(128);

    // Dedicated writer keeps stdout syscalls off the Tokio reactor and batches bursts.
    let stdout_thread = std::thread::Builder::new()
        .name("network-stdout".into())
        .spawn(move || {
            let stdout = io::stdout();
            let mut out = BufWriter::with_capacity(64 * 1024, stdout.lock());
            while let Some(first) = out_rx.blocking_recv() {
                if out.write_all(&first).is_err() {
                    std::process::exit(0);
                }
                while let Ok(more) = out_rx.try_recv() {
                    if out.write_all(&more).is_err() {
                        std::process::exit(0);
                    }
                }
                if out.flush().is_err() {
                    std::process::exit(0);
                }
            }
        })
        .map_err(|_| "Network output unavailable")?;

    // EOF on the private control pipe tears down the broker and every open socket.
    std::thread::Builder::new()
        .name("network-control".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                match read_frame(&mut input) {
                    Ok(None) => break,
                    Ok(Some(line)) => match serde_json::from_slice::<Command>(&line) {
                        Ok(cmd) => {
                            if cmd_tx.blocking_send(Input::Command(cmd)).is_err() {
                                break;
                            }
                        }
                        Err(_) => {
                            let _ = cmd_tx.blocking_send(Input::Invalid);
                            break;
                        }
                    },
                    Err(_) => {
                        let _ = cmd_tx.blocking_send(Input::Invalid);
                        break;
                    }
                }
            }
        })
        .map_err(|_| "Network control unavailable")?;

    let status = rt.block_on(broker(cmd_rx, out_tx));
    // Never block exit on background DNS/TLS blocking threads once stdin closes.
    rt.shutdown_background();
    let _ = stdout_thread.join();
    status
}

async fn broker(mut cmd_rx: Receiver<Input>, out_tx: Sender<Vec<u8>>) -> Result<()> {
    let client: Arc<OnceCell<reqwest::Client>> = Arc::new(OnceCell::new());
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<u64>();
    let mut streams: HashMap<u64, ActiveStream> = HashMap::new();
    let mut status = Ok(());

    loop {
        tokio::select! {
            maybe_input = cmd_rx.recv() => {
                match maybe_input {
                    None => break,
                    Some(Input::Invalid) => {
                        status = Err("Invalid network request");
                        break;
                    }
                    Some(Input::Command(cmd)) => {
                        while let Ok(finished_id) = done_rx.try_recv() {
                            streams.remove(&finished_id);
                        }
                        if let Err(err) = handle_command(
                            cmd,
                            &mut streams,
                            &client,
                            &out_tx,
                            &done_tx,
                        )
                        .await
                        {
                            status = Err(err);
                            break;
                        }
                    }
                }
            }
            Some(finished_id) = done_rx.recv() => {
                streams.remove(&finished_id);
            }
        }
    }

    for (_, stream) in streams.drain() {
        stream.task.abort();
    }
    drop(out_tx);
    status
}

async fn handle_command(
    cmd: Command,
    streams: &mut HashMap<u64, ActiveStream>,
    client: &Arc<OnceCell<reqwest::Client>>,
    out_tx: &Sender<Vec<u8>>,
    done_tx: &mpsc::UnboundedSender<u64>,
) -> Result<()> {
    match cmd {
        Command::Open { id, open } => {
            if id == 0 || streams.contains_key(&id) {
                return Err("Invalid network request");
            }
            let is_socket = !matches!(open, Open::Fetch { .. });
            let active_sockets = streams.values().filter(|s| s.is_socket).count();
            if streams.len() >= MAX_STREAMS || (is_socket && active_sockets >= MAX_SOCKETS) {
                let emitter = Emitter {
                    id,
                    credits: Arc::new(Semaphore::new(0)),
                    out: out_tx.clone(),
                };
                let _ = emitter
                    .send_event(json!({"error": "Too many network streams"}))
                    .await;
                return Ok(());
            }

            let credits = Arc::new(Semaphore::new(STREAM_WINDOW));
            let emitter = Emitter {
                id,
                credits: credits.clone(),
                out: out_tx.clone(),
            };
            let (write_tx, write_rx) = if is_socket {
                let (tx, rx) = mpsc::channel(WRITE_QUEUE);
                (Some(tx), Some(rx))
            } else {
                (None, None)
            };

            let task_client = client.clone();
            let task_emitter = emitter.clone();
            let task_done = done_tx.clone();
            let task = tokio::spawn(async move {
                let result = tokio::time::timeout(
                    Duration::from_secs(300),
                    run(open, write_rx, &task_client, &task_emitter),
                )
                .await
                .unwrap_or(Err("Network stream timed out"));
                let terminal = match result {
                    Ok(()) => json!({"done": true}),
                    Err(error) => json!({"error": error}),
                };
                let _ = task_emitter.send_event(terminal).await;
                let _ = task_done.send(id);
            });

            streams.insert(
                id,
                ActiveStream {
                    task,
                    writes: write_tx,
                    credits,
                    emitter,
                    is_socket,
                },
            );
            Ok(())
        }
        Command::Write { id, data, text } => {
            let bytes = decode(&data).map_err(|_| "Invalid network request")?;
            if text && std::str::from_utf8(&bytes).is_err() {
                return Err("Invalid UTF-8");
            }
            if let Some(stream) = streams.get(&id) {
                let Some(writes) = &stream.writes else {
                    return Err("Fetch streams are read-only");
                };
                match writes.try_send((bytes, text)) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        let emitter = stream.emitter.clone();
                        if let Some(stream) = streams.remove(&id) {
                            stream.task.abort();
                        }
                        let _ = emitter
                            .send_event(json!({"error": "Network write queue full or closed"}))
                            .await;
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {}
                }
            }
            Ok(())
        }
        Command::Credit { id, n } => {
            if n > 0
                && let Some(stream) = streams.get(&id)
            {
                let avail = stream.credits.available_permits();
                let add = n.min(STREAM_WINDOW.saturating_sub(avail));
                if add > 0 {
                    stream.credits.add_permits(add);
                }
            }
            Ok(())
        }
        Command::Close { id } => {
            if let Some(stream) = streams.remove(&id) {
                stream.task.abort();
            }
            Ok(())
        }
    }
}

async fn http_client(cell: &OnceCell<reqwest::Client>) -> Result<&reqwest::Client> {
    cell.get_or_try_init(|| async {
        tokio::task::spawn_blocking(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(45))
                .pool_max_idle_per_host(8)
                .pool_idle_timeout(Duration::from_secs(60))
                .tcp_nodelay(true)
                .build()
                .map_err(|_| "Fetch unavailable")
        })
        .await
        .map_err(|_| "Fetch unavailable")?
    })
    .await
}

async fn run(
    open: Open,
    rx: Option<Writes>,
    client: &OnceCell<reqwest::Client>,
    emitter: &Emitter,
) -> Result<()> {
    match open {
        Open::Fetch {
            url,
            method,
            headers,
            data,
            hosts,
        } => {
            let client = http_client(client).await?;
            fetch(
                client,
                url,
                FetchInit {
                    method,
                    headers,
                    body: data,
                },
                hosts,
                emitter,
            )
            .await
        }
        Open::WebSocket(url) => {
            let rx = rx.ok_or("Network control unavailable")?;
            websocket(url, rx, emitter).await
        }
        Open::Tcp(addr) => {
            let rx = rx.ok_or("Network control unavailable")?;
            socket(
                tokio::net::TcpStream::connect(addr)
                    .await
                    .map_err(|_| "TCP connection failed")?,
                rx,
                emitter,
            )
            .await
        }
        #[cfg(unix)]
        Open::Local(path) => {
            let rx = rx.ok_or("Network control unavailable")?;
            let canonical = std::fs::canonicalize(&path).map_err(|_| "Local socket unavailable")?;
            if canonical.as_os_str() != std::ffi::OsStr::new(&path) {
                return Err("Local sockets require canonical paths");
            }
            socket(
                tokio::net::UnixStream::connect(path)
                    .await
                    .map_err(|_| "Local socket connection failed")?,
                rx,
                emitter,
            )
            .await
        }
        #[cfg(windows)]
        Open::Local(path) => {
            let rx = rx.ok_or("Network control unavailable")?;
            let name = path
                .strip_prefix(r"\\.\pipe\")
                .filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']))
                .ok_or("Invalid local pipe name")?;
            let pipe = tokio::net::windows::named_pipe::ClientOptions::new()
                .open(format!(r"\\.\pipe\{name}"))
                .map_err(|_| "Local pipe connection failed")?;
            socket(pipe, rx, emitter).await
        }
    }
}

async fn fetch(
    client: &reqwest::Client,
    mut url: String,
    mut init: FetchInit,
    hosts: Vec<String>,
    emitter: &Emitter,
) -> Result<()> {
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
        emitter.emit(json!({"status": status, "url": url})).await?;
        let mut remaining = MAX_RESPONSE;
        while let Some(bytes) = response.chunk().await.map_err(|_| "Fetch stream failed")? {
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or("Response too large")?;
            for part in bytes.chunks(CHUNK) {
                emitter.emit(json!({"data": STANDARD.encode(part)})).await?;
            }
        }
        return Ok(());
    }
    Err("Too many redirects")
}

async fn socket(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    mut rx: Writes,
    emitter: &Emitter,
) -> Result<()> {
    let mut buf = vec![0; CHUNK];
    loop {
        tokio::select! {
            read = stream.read(&mut buf) => {
                let n = read.map_err(|_| "Socket read failed")?;
                if n == 0 { return Ok(()); }
                emitter.emit(json!({"data": STANDARD.encode(&buf[..n])})).await?;
            }
            item = rx.recv() => {
                let Some((bytes, _)) = item else { return Ok(()); };
                stream.write_all(&bytes).await.map_err(|_| "Socket write failed")?;
                emitter.emit_write_ack().await?;
            }
        }
    }
}

async fn websocket(url: String, mut rx: Writes, emitter: &Emitter) -> Result<()> {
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
                    emitter
                        .emit(json!({"data": STANDARD.encode(msg.into_data()), "text": text}))
                        .await?;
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
                emitter.emit_write_ack().await?;
            }
        }
    }
}
