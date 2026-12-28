//! Per-generation pull streams multiplexed over one persistent trusted helper.
//! Stopping or dropping a generation kills and reaps its helper immediately,
//! tearing down every active socket, keep-alive connection, and in-flight request.
use crate::plugin_resources::caught;
use bay_plugins::{
    lock,
    manifest::Manifest,
    network::{
        self, BrokerEvent, CREDIT_REPLENISH, Command as BrokerCommand, MAX_FRAME, MAX_SOCKETS,
        MAX_STREAMS, Open, STREAM_WINDOW, WRITE_QUEUE,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
};

const MAX_QUEUED_EVENTS: usize = STREAM_WINDOW + 4;
const WRITE_CHANNEL_CAPACITY: usize = MAX_STREAMS * (WRITE_QUEUE + 4);

#[derive(Default)]
pub struct Network {
    helper: Option<PathBuf>,
    stopped: AtomicBool,
    state: Arc<Mutex<State>>,
    broker_ready: Arc<Condvar>,
}

impl Drop for Network {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Default)]
struct State {
    next_stream: u64,
    next_broker: u64,
    opening: usize,
    opening_sockets: usize,
    launching_broker: bool,
    broker: Option<Arc<Broker>>,
    active: HashMap<u64, Stream>,
}

struct Broker {
    id: u64,
    pid: u32,
    child: Arc<Mutex<Child>>,
    writes: SyncSender<Vec<u8>>,
    alive: Arc<AtomicBool>,
}

impl Broker {
    fn is_alive(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let mut child = match self.child.try_lock() {
            Ok(child) => child,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            // The reader's Reaper or a concurrent kill is ending the helper.
            Err(TryLockError::WouldBlock) => return false,
        };
        let running = matches!(child.try_wait(), Ok(None));
        if !running {
            self.alive.store(false, Ordering::Release);
        }
        running
    }

    fn kill(&self) {
        self.alive.store(false, Ordering::Release);
        let mut child = match self.child.try_lock() {
            Ok(child) => child,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            // The reader is ending the helper itself.
            Err(TryLockError::WouldBlock) => return,
        };
        let _ = child.kill();
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        self.kill();
    }
}

struct Stream {
    broker_id: u64,
    pid: u32,
    transport: &'static str,
    readonly: bool,
    events: VecDeque<Value>,
    disconnected: bool,
    finished: bool,
    consumed_since_credit: usize,
    write_credits: usize,
}

impl Stream {
    fn new(broker: &Broker, readonly: bool, transport: &'static str) -> Self {
        Self {
            broker_id: broker.id,
            pid: broker.pid,
            readonly,
            transport,
            events: VecDeque::new(),
            disconnected: false,
            finished: false,
            consumed_since_credit: 0,
            write_credits: WRITE_QUEUE,
        }
    }
}

fn transport_name(open: &Open) -> &'static str {
    match open {
        Open::Fetch { .. } => "HTTP stream",
        Open::Tcp(_) => "TCP socket",
        Open::Local(_) => "Local socket",
        Open::WebSocket(_) => "WebSocket",
    }
}

/// Ends and reaps the helper once its reader is gone, however that happened.
struct Reaper(Arc<Mutex<Child>>);

impl Drop for Reaper {
    fn drop(&mut self) {
        let mut child = lock(&self.0);
        let _ = child.kill();
        let _ = child.wait();
    }
}

struct DisconnectOnExit {
    broker_id: u64,
    alive: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    ready: Arc<Condvar>,
}

impl Drop for DisconnectOnExit {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let mut state = lock(&self.state);
        mark_broker_dead(&mut state, self.broker_id);
        self.ready.notify_all();
    }
}

fn mark_broker_dead(state: &mut State, broker_id: u64) {
    if state.broker.as_ref().is_some_and(|b| b.id == broker_id) {
        state.broker = None;
    }
    for stream in state.active.values_mut() {
        if stream.broker_id == broker_id {
            stream.disconnected = true;
        }
    }
}

fn encode_command(cmd: &BrokerCommand) -> Result<Vec<u8>, String> {
    let mut frame = serde_json::to_vec(cmd).map_err(|_| "Invalid network request")?;
    frame.push(b'\n');
    if frame.len() as u64 > MAX_FRAME {
        return Err("Network request too large".into());
    }
    Ok(frame)
}

impl Network {
    /// The app always uses the bundled helper. CLI integration tests can point at
    /// the exact cargo-built binary without consulting PATH or the environment.
    pub fn with_helper(helper: PathBuf) -> Self {
        Self {
            helper: Some(helper),
            stopped: AtomicBool::new(false),
            state: Arc::default(),
            broker_ready: Arc::default(),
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
        lock(&self.state).active.len()
    }

    pub(crate) fn diagnostics(&self) -> Vec<String> {
        let state = lock(&self.state);
        let mut rows = state
            .active
            .iter()
            .map(|(id, s)| format!("{} #{id} · helper PID {}", s.transport, s.pid))
            .collect::<Vec<_>>();
        rows.sort();
        if state.opening > 0 {
            rows.push(format!("{} network helpers launching", state.opening));
        }
        rows
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let broker = {
            let mut state = lock(&self.state);
            state.active.clear();
            state.broker.take()
        };
        self.broker_ready.notify_all();
        if let Some(broker) = broker {
            broker.kill();
        }
    }

    // Keep the UI free to stop the generation even during a slow process launch.
    // A helper cannot make a connection until it receives an Open frame.
    fn open_with(
        &self,
        open: Open,
        start_broker: impl Fn(u64, Arc<Mutex<State>>, Arc<Condvar>) -> Result<Arc<Broker>, String>,
    ) -> Result<Value, String> {
        let is_socket = !matches!(open, Open::Fetch { .. });
        let (handle, frame, stream_template) = {
            let mut state = lock(&self.state);
            if self.stopped.load(Ordering::Acquire) {
                return Err("Network stopped".into());
            }
            let active_sockets = state.active.values().filter(|s| !s.readonly).count();
            if state.active.len() + state.opening >= MAX_STREAMS
                || (is_socket && active_sockets + state.opening_sockets >= MAX_SOCKETS)
            {
                return Err("Too many network streams".into());
            }
            state.next_stream += 1;
            let id = state.next_stream;
            let readonly = !is_socket;
            let transport = transport_name(&open);
            let frame = encode_command(&BrokerCommand::Open { id, open })?;
            state.opening += 1;
            if is_socket {
                state.opening_sockets += 1;
            }
            (id, frame, (readonly, transport))
        };

        let release_opening = |state: &mut State| {
            state.opening -= 1;
            if is_socket {
                state.opening_sockets -= 1;
            }
        };

        for attempt in 0..2 {
            let mut state = lock(&self.state);
            while state.launching_broker && !self.stopped.load(Ordering::Acquire) {
                state = self
                    .broker_ready
                    .wait(state)
                    .unwrap_or_else(|e| e.into_inner());
            }
            if self.stopped.load(Ordering::Acquire) {
                release_opening(&mut state);
                return Err("Network stopped".into());
            }

            let broker = if let Some(existing) = state.broker.clone() {
                if existing.is_alive() {
                    Some(existing)
                } else {
                    mark_broker_dead(&mut state, existing.id);
                    None
                }
            } else {
                None
            };

            let broker = match broker {
                Some(broker) => broker,
                None => {
                    state.launching_broker = true;
                    state.next_broker += 1;
                    let broker_id = state.next_broker;
                    drop(state);

                    let started = caught(|| {
                        start_broker(broker_id, self.state.clone(), self.broker_ready.clone())
                    });

                    state = lock(&self.state);
                    state.launching_broker = false;
                    self.broker_ready.notify_all();

                    match started {
                        Ok(broker) => {
                            if self.stopped.load(Ordering::Acquire) {
                                release_opening(&mut state);
                                drop(state);
                                broker.kill();
                                return Err("Network stopped".into());
                            }
                            state.broker = Some(broker.clone());
                            broker
                        }
                        Err(err) => {
                            release_opening(&mut state);
                            return Err(err);
                        }
                    }
                }
            };

            let (readonly, transport) = stream_template;
            state
                .active
                .insert(handle, Stream::new(&broker, readonly, transport));

            // A helper that ended before it was published has already told every stream it was going to. This one it can't
            // miss: the reader marks the streams under the lock held here.
            let sent = if broker.is_alive() {
                broker.writes.try_send(frame.clone())
            } else {
                Err(TrySendError::Disconnected(Vec::new()))
            };
            match sent {
                Ok(()) => {
                    release_opening(&mut state);
                    return Ok(json!({"handle": handle}));
                }
                Err(TrySendError::Disconnected(_)) => {
                    state.active.remove(&handle);
                    mark_broker_dead(&mut state, broker.id);
                    drop(state);
                    broker.kill();
                    if attempt == 0 {
                        continue;
                    }
                    let mut state = lock(&self.state);
                    release_opening(&mut state);
                    return Err("Network helper stopped".into());
                }
                Err(TrySendError::Full(_)) => {
                    state.active.remove(&handle);
                    release_opening(&mut state);
                    return Err("Network helper stopped".into());
                }
            }
        }

        let mut state = lock(&self.state);
        release_opening(&mut state);
        Err("Network helper stopped".into())
    }

    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value, String> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("Network stopped".into());
        }
        if !matches!(method, "network.read" | "network.cancel" | "network.write") {
            let open = Open::check(manifest, method, args)?;
            let path = self.executable()?;
            return self.open_with(open, |id, state, ready| {
                Broker::start(id, path.clone(), state, ready)
            });
        }

        let handle = args["handle"].as_u64().ok_or("Missing network handle")?;
        let mut state = lock(&self.state);
        if self.stopped.load(Ordering::Acquire) {
            return Err("Network stopped".into());
        }

        match method {
            "network.write" => {
                let (broker_id, readonly, disconnected, finished, write_credits) = {
                    let stream = state.active.get(&handle).ok_or("Unknown network handle")?;
                    (
                        stream.broker_id,
                        stream.readonly,
                        stream.disconnected,
                        stream.finished,
                        stream.write_credits,
                    )
                };
                if readonly {
                    return Err("Fetch streams are read-only".into());
                }
                if disconnected || finished || write_credits == 0 {
                    return Err("Network write queue full or closed".into());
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
                let frame = encode_command(&BrokerCommand::Write {
                    id: handle,
                    data: data.to_owned(),
                    text,
                })?;
                let broker = state
                    .broker
                    .as_ref()
                    .filter(|b| b.id == broker_id)
                    .ok_or("Network write queue full or closed")?;
                broker
                    .writes
                    .try_send(frame)
                    .map_err(|_| "Network write queue full or closed")?;
                if let Some(stream) = state.active.get_mut(&handle) {
                    stream.write_credits -= 1;
                }
                Ok(json!(true))
            }
            "network.cancel" => {
                let stream = state
                    .active
                    .remove(&handle)
                    .ok_or("Unknown network handle")?;
                if let Some(broker) = state.broker.as_ref().filter(|b| b.id == stream.broker_id)
                    && let Ok(frame) = encode_command(&BrokerCommand::Close { id: handle })
                    && matches!(broker.writes.try_send(frame), Err(TrySendError::Full(_)))
                {
                    // A wedged helper cannot process Close: kill it so cancellation always revokes sockets.
                    let broker = state.broker.take();
                    mark_broker_dead(&mut state, stream.broker_id);
                    drop(state);
                    if let Some(broker) = broker {
                        broker.kill();
                    }
                }
                Ok(json!(true))
            }
            _ => {
                let (popped, disconnected, credit_to_send) = {
                    let stream = state
                        .active
                        .get_mut(&handle)
                        .ok_or("Unknown network handle")?;
                    let popped = stream.events.pop_front().map(|event| {
                        let terminal = event["done"] == true || event.get("error").is_some();
                        (event, terminal)
                    });
                    let open = !stream.finished && !stream.disconnected;
                    if open && popped.is_some() {
                        stream.consumed_since_credit += 1;
                    }
                    let n = stream.consumed_since_credit;
                    let credit = (open && n >= CREDIT_REPLENISH).then_some((stream.broker_id, n));
                    (popped, stream.disconnected, credit)
                };

                // A full queue leaves the count as it is, for the next read to send.
                if let Some((broker_id, n)) = credit_to_send
                    && let Some(broker) = state.broker.as_ref().filter(|b| b.id == broker_id)
                    && let Ok(frame) = encode_command(&BrokerCommand::Credit { id: handle, n })
                    && broker.writes.try_send(frame).is_ok()
                    && let Some(stream) = state.active.get_mut(&handle)
                {
                    stream.consumed_since_credit = 0;
                }

                match popped {
                    Some((event, terminal)) => {
                        if terminal {
                            state.active.remove(&handle);
                        }
                        if let Some(error) = event["error"].as_str() {
                            return Err(error.to_string());
                        }
                        Ok(event)
                    }
                    None if disconnected => {
                        state.active.remove(&handle);
                        Err("Network helper stopped".into())
                    }
                    None => Ok(json!({"pending": true})),
                }
            }
        }
    }
}

impl Broker {
    fn start(
        id: u64,
        path: PathBuf,
        state: Arc<Mutex<State>>,
        ready: Arc<Condvar>,
    ) -> Result<Arc<Self>, String> {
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
        let alive = Arc::new(AtomicBool::new(true));
        let (writes, queue) = mpsc::sync_channel::<Vec<u8>>(WRITE_CHANNEL_CAPACITY);
        let broker = Arc::new(Self {
            id,
            pid,
            child: child.clone(),
            writes,
            alive: alive.clone(),
        });

        let disconnect = DisconnectOnExit {
            broker_id: id,
            alive: alive.clone(),
            state: state.clone(),
            ready,
        };
        let reaper = Reaper(child);
        thread::Builder::new()
            .name("plugin-network-read".into())
            .spawn(move || {
                // Reverse drop order: Reaper kills & reaps first, then DisconnectOnExit notifies state.
                let _disconnect = disconnect;
                let _reaper = reaper;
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
                    let Ok(event) = serde_json::from_slice::<BrokerEvent>(&line) else {
                        break;
                    };
                    let mut guard = lock(&state);
                    match event {
                        BrokerEvent::WriteAck { id: stream_id } => {
                            if let Some(stream) = guard.active.get_mut(&stream_id)
                                && stream.broker_id == id
                            {
                                stream.write_credits = (stream.write_credits + 1).min(WRITE_QUEUE);
                            }
                        }
                        BrokerEvent::Event {
                            id: stream_id,
                            payload,
                        } => {
                            if let Some(stream) = guard.active.get_mut(&stream_id)
                                && stream.broker_id == id
                            {
                                if stream.events.len() >= MAX_QUEUED_EVENTS {
                                    break;
                                }
                                if payload["done"] == true || payload.get("error").is_some() {
                                    stream.finished = true;
                                }
                                stream.events.push_back(payload);
                            }
                        }
                    }
                }
            })
            .map_err(|_| "Cannot start network reader")?;

        let alive_writer = alive;
        thread::Builder::new()
            .name("plugin-network-write".into())
            .spawn(move || {
                for frame in queue {
                    if input.write_all(&frame).is_err() {
                        alive_writer.store(false, Ordering::Release);
                        return;
                    }
                }
            })
            .map_err(|_| "Cannot start network writer")?;

        Ok(broker)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::plugin_resources::tests::{assert_exits, poison};
    use std::time::{Duration, Instant};

    /// A stand-in helper that answers each multiplexed Open frame, then stays alive until killed.
    fn network() -> (tempfile::TempDir, Network, Manifest) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("helper");
        // The shell writes it, so no other test's child can inherit the open file and block running it.
        let written = Command::new("/bin/sh")
            .args([
                "-c",
                r#"printf '%s\n' "$2" > "$1" && chmod 700 "$1""#,
                "test",
            ])
            .arg(&path)
            .arg(
                "#!/bin/sh\nwhile IFS= read -r line; do id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\\([0-9][0-9]*\\).*/\\1/p'); [ -n \"$id\" ] && printf '{\"kind\":\"event\",\"id\":%s,\"payload\":{\"status\":200}}\\n' \"$id\"; done",
            )
            .status()
            .unwrap();
        assert!(written.success());
        let manifest = bay_plugins::manifest::check(
            &json!({"id":"streams","name":"Streams","version":"1.0.0","manifestVersion":2,"apiVersion":1,
                "capabilities":[{"kind":"network","scope":{"type":"origin","origin":"https://example.org"}}]})
            .to_string(),
        )
        .unwrap();
        (dir, Network::with_helper(path), manifest)
    }

    fn fetch(network: &Network, manifest: &Manifest) -> Result<Value, String> {
        network.call(
            manifest,
            "network.fetch",
            json!({"url":"https://example.org"}),
        )
    }

    fn assert_answers(network: &Network, manifest: &Manifest, handle: &Value) {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let event = network
                .call(manifest, "network.read", handle.clone())
                .unwrap();
            if event["pending"] != true {
                assert_eq!(event, json!({"status":200}));
                return;
            }
            assert!(Instant::now() < deadline, "Timed out waiting for helper");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn panics_under_every_lock_leave_streams_usable_and_stoppable() {
        let (_dir, network, manifest) = network();
        let first = fetch(&network, &manifest).unwrap();
        let (child, pid) = {
            let state = lock(&network.state);
            let broker = state.broker.as_ref().unwrap();
            (broker.child.clone(), broker.pid)
        };
        poison(&network.state);
        poison(&child);
        assert_eq!(network.count(), 1);
        assert_eq!(network.diagnostics().len(), 1);
        assert_answers(&network, &manifest, &first);
        let second = fetch(&network, &manifest).unwrap();
        assert_answers(&network, &manifest, &second);
        assert_eq!(network.count(), 2);
        // Both streams share the exact same persistent helper process.
        assert_eq!(lock(&network.state).broker.as_ref().unwrap().pid, pid);
        network.stop();
        assert_eq!(network.count(), 0);
        assert_exits(pid);
        assert_eq!(fetch(&network, &manifest).unwrap_err(), "Network stopped");
    }

    #[test]
    fn a_panic_while_launching_frees_the_slot() {
        let (_dir, network, manifest) = network();
        for _ in 0..=MAX_STREAMS {
            assert!(
                network
                    .open_with(
                        Open::Fetch {
                            url: "https://example.org".into(),
                            method: "GET".into(),
                            headers: vec![],
                            data: None,
                            hosts: vec!["https://example.org".into()],
                        },
                        |_, _, _| panic!("while launching"),
                    )
                    .is_err()
            );
        }
        assert!(network.diagnostics().is_empty());
        let handle = fetch(&network, &manifest).unwrap();
        assert_answers(&network, &manifest, &handle);
    }

    #[test]
    fn a_reader_that_panics_ends_its_helper() {
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let reaper = Reaper(Arc::new(Mutex::new(child)));
        let reader = thread::spawn(move || {
            let _reaper = reaper;
            panic!("while reading");
        });
        assert!(reader.join().is_err());
        assert_exits(pid);
    }

    #[test]
    fn diagnostic_handles_omit_endpoints_and_vanish_on_stop() {
        let network = Network::default();
        let broker = Broker::start(
            1,
            "/usr/bin/true".into(),
            network.state.clone(),
            network.broker_ready.clone(),
        )
        .unwrap();
        for (id, open) in [
            (1, Open::WebSocket("private".into())),
            (2, Open::Local("private".into())),
            (3, Open::Tcp("private".into())),
        ] {
            network.state.lock().unwrap().active.insert(
                id,
                Stream::new(
                    &broker,
                    matches!(open, Open::Fetch { .. }),
                    transport_name(&open),
                ),
            );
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

    /// A broker over a helper that runs until it is killed, whose frames the test reads.
    fn stub(id: u64, queue: usize) -> (Arc<Broker>, mpsc::Receiver<Vec<u8>>) {
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let (writes, frames) = mpsc::sync_channel(queue);
        let broker = Broker {
            id,
            pid: child.id(),
            child: Arc::new(Mutex::new(child)),
            writes,
            alive: Arc::new(AtomicBool::new(true)),
        };
        (Arc::new(broker), frames)
    }

    #[test]
    fn a_helper_that_ends_before_it_is_published_is_started_again() {
        let network = Network::default();
        let frames = Mutex::new(Vec::new());
        let open = Open::WebSocket("private".into());
        let opened = network.open_with(open, |id, _, _| {
            let (broker, written) = stub(id, 4);
            broker.alive.store(id > 1, Ordering::Release);
            lock(&frames).push(written);
            Ok(broker)
        });
        assert!(opened.is_ok());
        let sent = |at: usize| lock(&frames)[at].try_recv().is_ok();
        assert!(!sent(0) && sent(1));
        assert_eq!(lock(&network.state).broker.as_ref().unwrap().id, 2);
    }

    #[test]
    fn credit_a_full_queue_refused_is_sent_by_a_later_read() {
        let (_dir, network, manifest) = network();
        let (broker, frames) = stub(1, 1);
        broker.writes.try_send(Vec::new()).unwrap();
        let mut stream = Stream::new(&broker, true, "HTTP stream");
        stream.events = vec![json!({"data": ""}); CREDIT_REPLENISH].into();
        let mut state = lock(&network.state);
        state.active.insert(1, stream);
        state.broker = Some(broker);
        drop(state);
        let read = || {
            network
                .call(&manifest, "network.read", json!({"handle": 1}))
                .unwrap()
        };
        for _ in 0..CREDIT_REPLENISH {
            read();
        }
        assert!(frames.try_recv().unwrap().is_empty());
        assert_eq!(read()["pending"], true);
        let credit: Value = serde_json::from_slice(&frames.try_recv().unwrap()).unwrap();
        assert_eq!(credit["n"], CREDIT_REPLENISH);
        read();
        assert!(frames.try_recv().is_err());
    }
}
