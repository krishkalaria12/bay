//! One generation owns one child, its turn queue and its two pipes. The supervisor
//! never blocks on a pipe or UI callback, so it can reap a wedged child on time.
//! Idle children consume no timer ticks. An EOF wakes the supervisor even at idle.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::plugin_resources::caught;
use async_channel::{Receiver, Sender};
use serde::Deserialize;
use serde_json::{Value, json};

const QUEUE: usize = 16;
const INPUT: usize = 1024 * 1024;
const OUTPUT: usize = 256 * 1024;
const CALLS: usize = 64;
const START: Duration = Duration::from_secs(2);
#[cfg(not(test))]
const TURN: Duration = Duration::from_secs(1);
#[cfg(test)]
const TURN: Duration = Duration::from_millis(150);

/// Only the parent creates this metadata. A child cannot request a user gesture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub generation: u64,
    pub id: u64,
    pub kind: String,
    pub user_activation: bool,
}

pub enum HostEvent {
    Call {
        turn: Turn,
        method: String,
        args: Value,
        reply: Reply,
    },
    Done {
        turn: Turn,
        result: Value,
        error: Option<String>,
        logs: Vec<String>,
        heap_bytes: u64,
    },
    Failed {
        generation: u64,
        error: String,
    },
}

/// One-shot answer scoped to the exact child pipe and turn. Dropping it denies the call.
pub struct Reply {
    sender: Option<SyncSender<Signal>>,
    id: u64,
}

impl Reply {
    pub fn respond(mut self, result: Result<Value, String>) {
        let response = match result {
            Ok(value) => json!({"ok": value}),
            Err(error) => json!({"error": error}),
        };
        let bytes = encode(&response, INPUT)
            .unwrap_or_else(|_| b"{\"error\":\"host response too large\"}\n".to_vec());
        self.send(bytes);
    }

    fn send(&mut self, bytes: Vec<u8>) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.try_send(Signal::Answer(self.id, bytes));
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if self.sender.is_some() {
            self.send(b"{\"error\":\"host call cancelled\"}\n".to_vec());
        }
    }
}

struct Job {
    turn: Turn,
    bytes: Vec<u8>,
    expires: Option<Instant>,
}

enum Signal {
    Submit(Job),
    Line(Vec<u8>),
    Answer(u64, Vec<u8>),
    Failed(String),
    Stop,
}

#[derive(Default)]
struct State {
    stopped: AtomicBool,
    pending: AtomicUsize,
    active: Mutex<Option<(Turn, Instant)>>,
}

pub struct PluginHost {
    pid: u32,
    generation: u64,
    next: AtomicU64,
    state: Arc<State>,
    signals: SyncSender<Signal>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl PluginHost {
    pub fn spawn(
        exe: &Path,
        generation: u64,
        source: &str,
    ) -> Result<(Self, Receiver<HostEvent>), String> {
        Self::spawn_with_cleanup(exe, generation, source, || {})
    }

    /// Run generation cleanup on the watchdog even if the UI is still awaiting
    /// a filesystem or keychain reply when the JavaScript process dies.
    pub fn spawn_with_cleanup(
        exe: &Path,
        generation: u64,
        source: &str,
        cleanup: impl FnOnce() + Send + 'static,
    ) -> Result<(Self, Receiver<HostEvent>), String> {
        Self::launch(
            #[cfg(windows)]
            exe,
            #[cfg(not(windows))]
            Command::new(exe).arg("--internal-plugin-host"),
            generation,
            source,
            cleanup,
        )
    }

    fn launch(
        #[cfg(windows)] exe: &Path,
        #[cfg(not(windows))] command: &mut Command,
        generation: u64,
        source: &str,
        cleanup: impl FnOnce() + Send + 'static,
    ) -> Result<(Self, Receiver<HostEvent>), String> {
        if source.len() > INPUT {
            return Err("plugin entry exceeds 1 MiB".into());
        }
        #[cfg(not(windows))]
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let (child, mut input, output) = {
            use bay_script_engine::host::windows::{Mode, spawn};
            spawn(exe, Mode::Plugin).map_err(|e| e.to_string())?
        };
        #[cfg(not(windows))]
        let (child, mut input, output) = {
            let mut child = Process(
                command
                    .env_clear()
                    .current_dir(dir.path())
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| e.to_string())?,
            );
            let input = child.0.stdin.take().ok_or("missing plugin input")?;
            let output = child.0.stdout.take().ok_or("missing plugin output")?;
            (child, input, output)
        };
        let pid = child.id();
        // Reserve room for a stop, a pipe failure, a reply and a frame even when every
        // accepted job is waiting. A full pipe never blocks the watchdog.
        let (signals, inbox) = mpsc::sync_channel(QUEUE + 4);
        let (events, receiver) = async_channel::bounded(QUEUE + 2);
        let (writes, outbox) = mpsc::sync_channel::<Vec<u8>>(1);
        let reader_tx = signals.clone();
        let reader = thread::Builder::new()
            .name("plugin-output".into())
            .spawn(move || {
                let mut reader = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    let read = (&mut reader)
                        .take(OUTPUT as u64 + 2)
                        .read_until(b'\n', &mut line);
                    let error = match read {
                        Ok(0) => "plugin host exited".to_owned(),
                        Ok(_) if line.pop() == Some(b'\n') && line.len() <= OUTPUT => {
                            if reader_tx.send(Signal::Line(line)).is_err() {
                                return;
                            }
                            continue;
                        }
                        Ok(_) => "invalid or oversized plugin frame".into(),
                        Err(e) => e.to_string(),
                    };
                    let _ = reader_tx.send(Signal::Failed(error));
                    return;
                }
            })
            .map_err(|e| e.to_string())?;
        let writer_tx = signals.clone();
        let writer = thread::Builder::new()
            .name("plugin-input".into())
            .spawn(move || {
                while let Ok(bytes) = outbox.recv() {
                    if let Err(e) = input.write_all(&bytes).and_then(|()| input.flush()) {
                        let _ = writer_tx.send(Signal::Failed(e.to_string()));
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let start = Job {
            turn: Turn {
                generation,
                id: 0,
                kind: "start".into(),
                user_activation: false,
            },
            bytes: encode(&json!({"kind":"start","source":source}), 6 * INPUT + 65536)?,
            expires: None,
        };
        let state = Arc::new(State::default());
        let worker = Supervisor {
            state: state.clone(),
            signals: signals.clone(),
            events,
            writes,
        };
        let task = thread::Builder::new()
            .name("plugin-watchdog".into())
            .spawn(move || {
                let result = caught(|| worker.run(start, inbox));
                let stopped = worker.state.stopped.swap(true, Ordering::SeqCst);
                cleanup();
                if let Err(error) = result
                    && !stopped
                {
                    let _ = worker
                        .events
                        .try_send(HostEvent::Failed { generation, error });
                }
                drop(worker);
                drop(child);
                let _ = reader.join();
                let _ = writer.join();
                #[cfg(not(windows))]
                drop(dir);
            })
            .map_err(|e| e.to_string())?;
        Ok((
            Self {
                pid,
                generation,
                next: AtomicU64::new(1),
                state,
                signals,
                task: Mutex::new(Some(task)),
            },
            receiver,
        ))
    }

    /// For the local inspector only. Never use a PID as a process handle.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Check immediately before dispatching a call, including after any asynchronous wait.
    pub fn is_current(&self, turn: &Turn) -> bool {
        !self.state.stopped.load(Ordering::SeqCst)
            && self
                .state
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|(active, at)| active == turn && Instant::now() < *at)
    }

    pub fn send(&self, payload: Value, user_activation: bool) -> Result<u64, String> {
        self.enqueue(payload, user_activation, None)
    }

    /// Short-lived decisions include their queue wait in the caller's budget.
    pub fn send_with_timeout(
        &self,
        payload: Value,
        user_activation: bool,
        timeout: Duration,
    ) -> Result<u64, String> {
        let at = Instant::now()
            .checked_add(timeout)
            .ok_or("invalid plugin timeout")?;
        self.enqueue(payload, user_activation, Some(at))
    }

    fn enqueue(
        &self,
        payload: Value,
        user_activation: bool,
        expires: Option<Instant>,
    ) -> Result<u64, String> {
        if self.state.stopped.load(Ordering::SeqCst) {
            return Err("plugin stopped".into());
        }
        let kind = payload["kind"]
            .as_str()
            .filter(|kind| !kind.is_empty() && *kind != "start" && kind.len() < 64)
            .ok_or("invalid plugin turn")?;
        let bytes = encode(&payload, INPUT)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let turn = Turn {
            generation: self.generation,
            id,
            kind: kind.into(),
            user_activation,
        };
        self.state
            .pending
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < QUEUE).then_some(n + 1)
            })
            .map_err(|_| "plugin queue full")?;
        if self
            .signals
            .try_send(Signal::Submit(Job {
                turn,
                bytes,
                expires,
            }))
            .is_err()
        {
            self.state.pending.fetch_sub(1, Ordering::SeqCst);
            return Err("plugin stopped or queue full".into());
        }
        Ok(id)
    }

    /// Wake the watchdog without waiting for the child and pipe threads to exit.
    pub(crate) fn request_stop(&self) {
        self.state.stopped.store(true, Ordering::SeqCst);
        let _ = self.signals.try_send(Signal::Stop);
    }

    pub fn stop(&self) {
        self.request_stop();
        if let Some(task) = self.task.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = task.join();
        }
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(windows))]
struct Process(Child);
#[cfg(not(windows))]
impl Process {
    fn id(&self) -> u32 {
        self.0.id()
    }
}
#[cfg(not(windows))]
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn encode(value: &Value, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("plugin message too large".into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum Frame {
    Call {
        call: String,
        args: Value,
    },
    Done {
        done: bool,
        result: Value,
        error: Option<String>,
        logs: Vec<String>,
        heap_bytes: u64,
    },
}

struct Supervisor {
    state: Arc<State>,
    signals: SyncSender<Signal>,
    events: Sender<HostEvent>,
    writes: SyncSender<Vec<u8>>,
}

impl Supervisor {
    fn emit(&self, event: HostEvent) -> Result<(), String> {
        if self.events.len() > QUEUE {
            return Err("plugin callback queue full".into());
        }
        self.events
            .try_send(event)
            .map_err(|_| "plugin event receiver closed".into())
    }

    fn write(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.writes
            .try_send(bytes)
            .map_err(|_| "plugin input unavailable".into())
    }

    fn run(&self, start: Job, inbox: mpsc::Receiver<Signal>) -> Result<(), String> {
        let mut queue = VecDeque::from([start]);
        let mut current: Option<(Turn, Instant)> = None;
        let mut calls = 0;
        let mut awaiting = false;
        while !self.state.stopped.load(Ordering::SeqCst) {
            if current.is_none()
                && let Some(job) = queue.pop_front()
            {
                let now = Instant::now();
                let budget = if job.turn.id == 0 { START } else { TURN };
                let deadline = job.expires.map_or(now + budget, |at| at.min(now + budget));
                if deadline <= now {
                    self.state.pending.fetch_sub(1, Ordering::SeqCst);
                    self.emit(HostEvent::Done {
                        turn: job.turn,
                        result: Value::Null,
                        error: Some("plugin turn expired in queue".into()),
                        logs: Vec::new(),
                        heap_bytes: 0,
                    })?;
                    continue;
                }
                current = Some((job.turn, deadline));
                *self.state.active.lock().unwrap_or_else(|e| e.into_inner()) = current.clone();
                calls = 0;
                self.write(job.bytes)?;
            }
            let signal = if let Some((_, at)) = &current {
                let remaining = at
                    .checked_duration_since(Instant::now())
                    .ok_or("plugin deadline exceeded")?;
                inbox
                    .recv_timeout(remaining)
                    .map_err(|_| "plugin deadline exceeded")?
            } else {
                inbox.recv().map_err(|_| "plugin stopped")?
            };
            // A queued frame can wake recv_timeout after its deadline if this
            // thread was descheduled. Never deliver a late decision as success.
            if current
                .as_ref()
                .is_some_and(|(_, at)| Instant::now() >= *at)
            {
                return Err("plugin deadline exceeded".into());
            }
            match signal {
                Signal::Stop => return Ok(()),
                Signal::Failed(error) => return Err(error),
                Signal::Submit(job) => queue.push_back(job),
                Signal::Answer(id, bytes) => {
                    if !awaiting || current.as_ref().map(|(turn, _)| turn.id) != Some(id) {
                        return Err("stale plugin reply".into());
                    }
                    awaiting = false;
                    self.write(bytes)?;
                }
                Signal::Line(line) => {
                    if awaiting {
                        return Err("unexpected plugin frame during host call".into());
                    }
                    let (turn, _) = current.as_ref().ok_or("unsolicited plugin frame")?;
                    match serde_json::from_slice::<Frame>(&line)
                        .map_err(|_| "malformed plugin frame")?
                    {
                        Frame::Call { call, args } => {
                            calls += 1;
                            if calls > CALLS {
                                return Err("too many plugin calls".into());
                            }
                            awaiting = true;
                            self.emit(HostEvent::Call {
                                turn: turn.clone(),
                                method: call,
                                args,
                                reply: Reply {
                                    sender: Some(self.signals.clone()),
                                    id: turn.id,
                                },
                            })?;
                        }
                        Frame::Done {
                            done,
                            result,
                            error,
                            logs,
                            heap_bytes,
                        } => {
                            if !done {
                                return Err("invalid plugin completion".into());
                            }
                            self.state
                                .active
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .take();
                            if turn.id != 0 {
                                self.state.pending.fetch_sub(1, Ordering::SeqCst);
                            }
                            self.emit(HostEvent::Done {
                                turn: turn.clone(),
                                result,
                                error,
                                logs,
                                heap_bytes,
                            })?;
                            current = None;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outbound_messages_are_bounded_and_one_line() {
        let message = json!({"text": "one\ntwo"});
        let bytes = encode(&message, INPUT).unwrap();
        assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 1);
        assert!(encode(&message, bytes.len() - 2).is_err());
        assert!(
            PluginHost::spawn(Path::new("missing"), 1, &"x".repeat(INPUT + 1))
                .is_err_and(|error| error.contains("1 MiB"))
        );
    }

    #[test]
    fn dropped_or_oversize_answers_deny_instead_of_stalling() {
        let (tx, rx) = mpsc::sync_channel(1);
        for answer in [None, Some(json!("x".repeat(INPUT)))] {
            let reply = Reply {
                sender: Some(tx.clone()),
                id: 7,
            };
            if let Some(value) = answer {
                reply.respond(Ok(value));
            } else {
                drop(reply);
            }
            let Signal::Answer(7, bytes) = rx.try_recv().unwrap() else {
                panic!("wrong answer")
            };
            assert!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"].is_string());
            assert!(rx.try_recv().is_err());
        }
    }

    #[cfg(unix)]
    fn host(script: &str) -> (PluginHost, Receiver<HostEvent>) {
        PluginHost::launch(
            Command::new("/bin/sh").args(["-c", script]),
            42,
            "entry",
            || {},
        )
        .unwrap()
    }

    #[cfg(unix)]
    const DONE: &str =
        r#"echo '{"done":true,"result":123,"error":null,"logs":["hello"],"heapBytes":35}'"#;

    #[cfg(unix)]
    #[test]
    fn serialized_turns_keep_gestures_local_and_reject_stale_calls() {
        let (host, events) = host(&format!(
            r#"
        read -r start || exit 1
        {DONE}
        while read -r request; do
            echo '{{"call":"browser.snapshot","args":{{"x":3}}}}'
            read -r answer || exit 1
            [ "$answer" = '{{"ok":true}}' ] || exit 2
            {DONE}
        done"#
        ));
        let HostEvent::Done {
            turn,
            logs,
            heap_bytes,
            ..
        } = events.recv_blocking().unwrap()
        else {
            panic!("no start")
        };
        assert_eq!(turn.id, 0);
        assert!(host.pid() > 0);
        assert_eq!(logs, ["hello"]);
        assert_eq!(heap_bytes, 35);
        let command = host
            .send(json!({"kind":"command","id":"hi"}), true)
            .unwrap();
        let event = host
            .send(json!({"kind":"event","event":{}}), false)
            .unwrap();
        for id in [command, event] {
            let HostEvent::Call {
                turn,
                method,
                args,
                reply,
            } = events.recv_blocking().unwrap()
            else {
                panic!("no call")
            };
            assert_eq!(turn.generation, 42);
            assert_eq!(turn.id, id);
            assert_eq!(turn.user_activation, id == command);
            assert_eq!(method, "browser.snapshot");
            assert_eq!(args["x"], 3);
            assert!(host.is_current(&turn));
            assert!(!host.is_current(&Turn {
                generation: 41,
                ..turn.clone()
            }));
            reply.respond(Ok(json!(true)));
            let HostEvent::Done {
                turn: finished,
                result,
                ..
            } = events.recv_blocking().unwrap()
            else {
                panic!("no done")
            };
            assert_eq!(finished, turn);
            assert_eq!(result, 123);
            assert!(!host.is_current(&turn));
        }
        host.stop();
        assert!(events.recv_blocking().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stop_invalidates_an_unanswered_call_with_a_full_queue() {
        let (host, events) =
            host(r#"read -r start; echo '{"call":"settings.get","args":{}}'; read -r reply"#);
        let HostEvent::Call { turn, reply, .. } = events.recv_blocking().unwrap() else {
            panic!("no call")
        };
        for _ in 0..QUEUE {
            host.send(json!({"kind":"event"}), false).unwrap();
        }
        assert!(
            host.send(json!({"kind":"event"}), false)
                .unwrap_err()
                .contains("full")
        );
        host.stop();
        assert!(!host.is_current(&turn));
        assert!(host.send(json!({"kind":"event"}), false).is_err());
        reply.respond(Ok(Value::Null));
        assert!(events.recv_blocking().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn parent_deadline_kills_a_child_that_is_not_reading_its_pipe() {
        let (host, events) = host(&format!("read -r start; {DONE}; exec /bin/sleep 30"));
        assert!(matches!(events.recv_blocking(), Ok(HostEvent::Done { .. })));
        host.send(json!({"kind":"event","data":"x".repeat(INPUT/2)}), false)
            .unwrap();
        let HostEvent::Failed { error, generation } = events.recv_blocking().unwrap() else {
            panic!("missing deadline")
        };
        assert!(error.contains("deadline"));
        assert_eq!(generation, 42);
        host.stop();
    }

    #[cfg(unix)]
    #[test]
    fn expired_decisions_never_reach_the_child() {
        let (host, events) = host(&format!(
            "read -r start; {DONE}; read -r request; {DONE}; read -r wait"
        ));
        assert!(matches!(events.recv_blocking(), Ok(HostEvent::Done { .. })));
        let expired = host
            .send_with_timeout(json!({"kind":"hook"}), false, Duration::ZERO)
            .unwrap();
        let next = host.send(json!({"kind":"event"}), false).unwrap();
        assert!(
            matches!(events.recv_blocking(), Ok(HostEvent::Done {turn, error: Some(_), ..}) if turn.id == expired)
        );
        assert!(
            matches!(events.recv_blocking(), Ok(HostEvent::Done {turn, error: None, ..}) if turn.id == next)
        );
        host.stop();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_malformed_frames_and_detects_idle_child_exit() {
        let (_host, events) = host("read -r start; echo invalid");
        assert!(matches!(
            events.recv_blocking(),
            Ok(HostEvent::Failed { .. })
        ));
        let (_host, events) = host(&format!("read -r start; {DONE}"));
        assert!(matches!(events.recv_blocking(), Ok(HostEvent::Done { .. })));
        assert!(matches!(
            events.recv_blocking(),
            Ok(HostEvent::Failed { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_panic_in_the_watchdog_still_stops_the_generation() {
        use crate::plugin_resources::tests::{assert_exits, send_will_panic};

        let (done, wait) = mpsc::sync_channel(1);
        let (host, events) = PluginHost::launch(
            Command::new("/bin/sh").args([
                "-c",
                &format!("read -r start; {DONE}; read -r go; {DONE}; exec /bin/sleep 30"),
            ]),
            42,
            "entry",
            move || done.send(()).unwrap(),
        )
        .unwrap();
        assert!(matches!(events.recv_blocking(), Ok(HostEvent::Done { .. })));
        send_will_panic(&events);
        host.send(json!({"kind":"event"}), false).unwrap();
        wait.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_exits(host.pid());
        assert!(host.send(json!({"kind":"event"}), false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn child_exit_runs_cleanup_without_waiting_for_the_event_consumer() {
        let (done, wait) = mpsc::sync_channel(1);
        let (host, _unread) = PluginHost::launch(
            Command::new("/bin/sh").args(["-c", "read -r start; exit 1"]),
            42,
            "entry",
            move || done.send(()).unwrap(),
        )
        .unwrap();
        wait.recv_timeout(Duration::from_secs(3)).unwrap();
        host.stop();
    }
}
