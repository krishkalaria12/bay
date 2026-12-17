//! Per-generation pull streams. Each transport has its own trusted helper and
//! two bounded queues. Dropping a handle closes the queues and kills the helper,
//! including in-flight DNS/TLS and a writer blocked on a slow peer.
use bay_plugins::{
    manifest::Manifest,
    network::{self, MAX_FRAME, Open},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
};

#[derive(Default)]
pub struct Network {
    helper: Option<PathBuf>,
    stopped: AtomicBool,
    streams: Mutex<Streams>,
}

#[derive(Default)]
struct Streams {
    next: u64,
    opening: usize,
    active: HashMap<u64, Stream>,
}

struct Stream {
    child: Arc<Mutex<Child>>,
    events: Receiver<Value>,
    writes: SyncSender<Vec<u8>>,
    pid: u32,
    transport: &'static str,
    readonly: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.try_lock() {
            let _ = child.kill();
        }
    }
}

impl Network {
    /// The app always uses the bundled helper. CLI integration tests can point at
    /// the exact cargo-built binary without consulting PATH or the environment.
    pub fn with_helper(helper: PathBuf) -> Self {
        Self {
            helper: Some(helper),
            ..Self::default()
        }
    }
    fn executable(&self) -> Result<PathBuf, String> {
        if let Some(path) = &self.helper {
            return Ok(path.clone());
        }
        let exe = std::env::current_exe().map_err(|_| "Network helper unavailable")?;
        let dir = exe.parent().ok_or("No app folder")?;
        Ok(if cfg!(target_os = "macos") {
            dir.join("bay-plugin-network")
        } else {
            dir.join("bay-cli")
                .join(if cfg!(windows) { "bay.exe" } else { "bay" })
        })
    }
    pub fn count(&self) -> usize {
        self.streams.lock().map_or(0, |s| s.active.len())
    }
    pub(crate) fn diagnostics(&self) -> Vec<String> {
        let Ok(streams) = self.streams.lock() else {
            return vec![];
        };
        let mut rows = streams
            .active
            .iter()
            .map(|(id, s)| format!("{} #{id} · helper PID {}", s.transport, s.pid))
            .collect::<Vec<_>>();
        rows.sort();
        if streams.opening > 0 {
            rows.push(format!("{} network helpers launching", streams.opening));
        }
        rows
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut state) = self.streams.lock() {
            state.active.clear();
        }
    }
    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value, String> {
        let mut state = self.streams.lock().map_err(|_| "Network unavailable")?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("Network stopped".into());
        }
        if !matches!(method, "network.read" | "network.cancel" | "network.write") {
            let open = Open::check(manifest, method, args)?;
            if state.active.len() + state.opening >= 4 {
                return Err("Too many network streams".into());
            }
            let mut first = serde_json::to_vec(&open).map_err(|_| "Invalid network request")?;
            first.push(b'\n');
            if first.len() as u64 > MAX_FRAME {
                return Err("Network request too large".into());
            }
            let path = self.executable()?;
            // Keep the UI free to stop the generation even during a slow process launch.
            // A helper cannot make a connection until it receives the first frame.
            state.opening += 1;
            drop(state);
            let stream = Stream::start(path, &open);
            let mut state = self.streams.lock().map_err(|_| "Network unavailable")?;
            state.opening -= 1;
            let stream = stream?;
            if self.stopped.load(Ordering::Acquire) {
                return Err("Network stopped".into());
            }
            stream
                .writes
                .try_send(first)
                .map_err(|_| "Network helper stopped")?;
            state.next += 1;
            let handle = state.next;
            state.active.insert(handle, stream);
            return Ok(json!({"handle":handle}));
        }
        let handle = args["handle"].as_u64().ok_or("Missing network handle")?;
        let stream = state.active.get(&handle).ok_or("Unknown network handle")?;
        match method {
            "network.write" => {
                if stream.readonly {
                    return Err("Fetch streams are read-only".into());
                }
                let data = args["data"].as_str().ok_or("Missing network data")?;
                let text = args
                    .get("text")
                    .map_or(Some(false), Value::as_bool)
                    .ok_or("Invalid text flag")?;
                let bytes = network::decode(data)?;
                if text && std::str::from_utf8(&bytes).is_err() {
                    return Err("Invalid UTF-8".into());
                }
                let mut frame = json!({"data":data,"text":text}).to_string().into_bytes();
                frame.push(b'\n');
                stream
                    .writes
                    .try_send(frame)
                    .map_err(|_| "Network write queue full or closed")?;
                Ok(json!(true))
            }
            "network.cancel" => {
                state.active.remove(&handle);
                Ok(json!(true))
            }
            _ => match stream.events.try_recv() {
                Ok(event) => {
                    if event["done"] == true || event.get("error").is_some() {
                        state.active.remove(&handle);
                    }
                    if let Some(error) = event["error"].as_str() {
                        return Err(error.to_string());
                    }
                    Ok(event)
                }
                Err(TryRecvError::Empty) => Ok(json!({"pending":true})),
                Err(TryRecvError::Disconnected) => {
                    state.active.remove(&handle);
                    Err("Network helper stopped".into())
                }
            },
        }
    }
}

impl Stream {
    fn start(path: PathBuf, open: &Open) -> Result<Self, String> {
        let mut cmd = Command::new(path);
        cmd.arg("--internal-plugin-network").env_clear();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
            // Winsock loads its providers from under SystemRoot: without it every socket fails (WSAEPROVIDERFAILEDINIT).
            if let Some(root) = std::env::var_os("SystemRoot") {
                cmd.env("SystemRoot", root);
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Network helper unavailable")?;
        let mut input = child.stdin.take().expect("piped input");
        let output = child.stdout.take().expect("piped output");
        let pid = child.id();
        let child = Arc::new(Mutex::new(child));
        let (send, events) = mpsc::sync_channel(4);
        let (writes, queue) = mpsc::sync_channel::<Vec<u8>>(4);
        let stream = Self {
            child: child.clone(),
            events,
            writes,
            pid,
            readonly: matches!(open, Open::Fetch { .. }),
            transport: match open {
                Open::Fetch { .. } => "HTTP stream",
                Open::Tcp(_) => "TCP socket",
                Open::Local(_) => "Local socket",
                Open::WebSocket(_) => "WebSocket",
            },
        };
        let reader = thread::Builder::new()
            .name("plugin-network-read".into())
            .spawn(move || {
                let mut reader = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    if !matches!(
                        reader.by_ref().take(MAX_FRAME).read_until(b'\n', &mut line),
                        Ok(1..)
                    ) || !line.ends_with(b"\n")
                    {
                        break;
                    }
                    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                        break;
                    };
                    if send.send(value).is_err() {
                        break;
                    }
                }
                if let Ok(mut child) = child.lock() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            });
        if reader.is_err() {
            if let Ok(mut child) = stream.child.lock() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err("Cannot start network reader".into());
        }
        thread::Builder::new()
            .name("plugin-network-write".into())
            .spawn(move || {
                for frame in queue {
                    if input.write_all(&frame).is_err() {
                        return;
                    }
                }
            })
            .map_err(|_| "Cannot start network writer")?;
        Ok(stream)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_handles_omit_endpoints_and_vanish_on_stop() {
        let network = Network::default();
        for (id, open) in [
            (1, Open::WebSocket("private".into())),
            (2, Open::Local("private".into())),
            (3, Open::Tcp("private".into())),
        ] {
            // No request is sent. This stand-in exits without opening sockets.
            let stream = Stream::start("/usr/bin/true".into(), &open).unwrap();
            network.streams.lock().unwrap().active.insert(id, stream);
        }
        let rows = network.diagnostics().join(" ");
        assert!(
            rows.contains("TCP socket #3")
                && rows.contains("WebSocket #1")
                && rows.contains("Local socket #2")
        );
        assert!(!rows.contains("private"));
        network.stop();
        assert!(network.diagnostics().is_empty());
    }
}
