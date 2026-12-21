//! Per-generation pull streams. Each transport has its own trusted helper and
//! two bounded queues. Dropping a handle closes the queues and kills the helper,
//! including in-flight DNS/TLS and a writer blocked on a slow peer.
use crate::plugin_resources::pipe::{HandleRegistry, encode_line, spawn_line_reader, spawn_writer};
use bay_plugins::{
    manifest::Manifest,
    network::{self, MAX_FRAME, Open},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
};

#[derive(Default)]
pub struct Network {
    helper: Option<PathBuf>,
    streams: Mutex<HandleRegistry<Stream>>,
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

#[derive(Deserialize)]
struct WriteArgs {
    data: String,
    #[serde(default)]
    text: bool,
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
        let dir = std::env::current_exe()
            .map_err(|_| "Network helper unavailable")?
            .parent()
            .ok_or("No app folder")?
            .to_path_buf();
        Ok(if cfg!(target_os = "macos") {
            dir.join("bay-plugin-network")
        } else {
            dir.join("bay-cli")
                .join(if cfg!(windows) { "bay.exe" } else { "bay" })
        })
    }

    pub fn count(&self) -> usize {
        self.streams.lock().map_or(0, |s| s.active_count())
    }

    pub(crate) fn diagnostics(&self) -> Vec<String> {
        let Ok(streams) = self.streams.lock() else {
            return vec![];
        };
        let (mut rows, mut opening) = (Vec::new(), 0usize);
        for (id, slot) in &streams.slots {
            match slot {
                Some(s) => rows.push(format!("{} #{id} · helper PID {}", s.transport, s.pid)),
                None => opening += 1,
            }
        }
        rows.sort();
        if opening > 0 {
            rows.push(format!("{opening} network helpers launching"));
        }
        rows
    }

    pub fn stop(&self) {
        if let Ok(mut state) = self.streams.lock() {
            drop(state.stop());
        }
    }

    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value, String> {
        let mut state = self.streams.lock().map_err(|_| "Network unavailable")?;
        if state.stopped {
            return Err("Network stopped".into());
        }
        if !matches!(method, "network.read" | "network.cancel" | "network.write") {
            let open = Open::check(manifest, method, args)?;
            let first = encode_line(&open, MAX_FRAME as usize - 1)
                .map_err(|_| "Network request too large")?;
            let path = self.executable()?;
            let handle = state.reserve(4, "Too many network streams")?;
            drop(state);
            let stream = Stream::start(path, &open);
            let mut state = self.streams.lock().map_err(|_| "Network unavailable")?;
            let Ok(stream) = stream else {
                state.remove(handle);
                return Err(stream.err().unwrap());
            };
            if state.stopped {
                state.remove(handle);
                return Err("Network stopped".into());
            }
            stream.writes.try_send(first).map_err(|_| {
                state.remove(handle);
                "Network helper stopped"
            })?;
            state.slots.insert(handle, Some(stream));
            return Ok(json!({"handle": handle}));
        }
        let handle = args["handle"].as_u64().ok_or("Missing network handle")?;
        let stream = state.get(handle).ok_or("Unknown network handle")?;
        match method {
            "network.write" => {
                if stream.readonly {
                    return Err("Fetch streams are read-only".into());
                }
                let WriteArgs { data, text } =
                    serde_json::from_value(args).map_err(|_| "Missing network data")?;
                let bytes = network::decode(&data)?;
                if text && std::str::from_utf8(&bytes).is_err() {
                    return Err("Invalid UTF-8".into());
                }
                let frame = encode_line(&json!({"data": data, "text": text}), usize::MAX)?;
                stream
                    .writes
                    .try_send(frame)
                    .map_err(|_| "Network write queue full or closed")?;
                Ok(json!(true))
            }
            "network.cancel" => {
                state.remove(handle);
                Ok(json!(true))
            }
            _ => match stream.events.try_recv() {
                Ok(event) => {
                    if event["done"] == true || event.get("error").is_some() {
                        state.remove(handle);
                    }
                    if let Some(error) = event["error"].as_str() {
                        return Err(error.to_string());
                    }
                    Ok(event)
                }
                Err(TryRecvError::Empty) => Ok(json!({"pending": true})),
                Err(TryRecvError::Disconnected) => {
                    state.remove(handle);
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
        let input = child.stdin.take().expect("piped input");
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
        let reader = spawn_line_reader(
            "plugin-network-read",
            output,
            MAX_FRAME as usize - 1,
            move |line| {
                serde_json::from_slice(&line)
                    .ok()
                    .is_some_and(|v| send.send(v).is_ok())
            },
            move |_| {
                if let Ok(mut c) = child.lock() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            },
        );
        if reader.is_err() {
            if let Ok(mut c) = stream.child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
            return Err("Cannot start network reader".into());
        }
        spawn_writer("plugin-network-write", input, queue, false, |_| {})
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
            let stream = Stream::start("/usr/bin/true".into(), &open).unwrap();
            network
                .streams
                .lock()
                .unwrap()
                .slots
                .insert(id, Some(stream));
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
