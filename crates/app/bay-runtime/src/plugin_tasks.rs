//! Generation-local one-shot timers and computation-only JavaScript workers.
//! A worker gets its own QuickJS child and a JSON argument, never a parent's
//! transport, globals, grants, log sink or user activation.
use crate::plugin_policy::named;
use crate::plugin_process::{HostEvent, PluginHost};
use crate::plugin_resources::caught;
use async_channel::{Receiver, Sender};
use bay_plugins::capabilities::CapabilityKind;
use bay_plugins::manifest::Manifest;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const TIMERS: usize = 16;
const WORKERS: usize = 2;
const MESSAGE: usize = 64 * 1024;
const STOPPED: &str = "Plugin tasks stopped";

#[derive(Default)]
struct State {
    stopped: bool,
    next: u64,
    timers: BTreeMap<u64, (Instant, String)>,
    scheduling: bool,
    // Reserve before spawning. Never hold the lock across process creation.
    workers: BTreeMap<u64, Option<Arc<PluginHost>>>,
}

impl State {
    fn allocate(&mut self) -> Result<u64, String> {
        if self.next >= (1 << 53) - 1 {
            return Err("Task identifiers exhausted".into());
        }
        self.next += 1;
        Ok(self.next)
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    events: Sender<Value>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn active(&self) -> Result<MutexGuard<'_, State>, String> {
        let state = self.lock();
        if state.stopped {
            return Err(STOPPED.into());
        }
        Ok(state)
    }

    fn schedule(&self) {
        let mut state = self.lock();
        while let Some((&id, &(deadline, _))) = state.timers.iter().min_by_key(|(_, t)| t.0) {
            if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
                (state, _) = self
                    .changed
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            }
            if let Some((_, name)) = state.timers.remove(&id) {
                // Scheduling reserves a queue slot. Only stop can close it.
                let _ = self
                    .events
                    .try_send(json!({"name":"timer","data":{"name":name,"id":id}}));
            }
        }
        state.scheduling = false;
    }
}

pub struct Tasks {
    exe: PathBuf,
    shared: Arc<Shared>,
    events: Receiver<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delay {
    name: String,
    ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    name: String,
    id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    name: String,
    source: String,
    #[serde(default)]
    input: Value,
}

impl Tasks {
    pub fn new(executable: PathBuf) -> Self {
        let (tx, events) = async_channel::bounded(TIMERS);
        Self {
            exe: executable,
            shared: Arc::new(Shared {
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
                events: tx,
            }),
            events,
        }
    }

    /// Consume from one event loop. Recheck generation and approval before
    /// enqueueing a timer event as a background turn with no user activation.
    pub fn events(&self) -> Receiver<Value> {
        self.events.clone()
    }

    pub(crate) fn diagnostics(&self) -> Vec<String> {
        self.shared
            .lock()
            .workers
            .iter()
            .map(|(id, host)| match host {
                Some(host) => format!("Worker #{id} · PID {}", host.pid()),
                None => format!("Worker #{id} · launching"),
            })
            .collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let state = self.shared.lock();
        (state.timers.len(), state.workers.values().flatten().count())
    }

    /// Run on a background executor. The main thread can always call stop().
    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Result<Value, String> {
        let invalid = |_| "Invalid task arguments".to_string();
        match method {
            "timers.set" | "timers.sleep" => {
                let Delay { name, ms } = serde_json::from_value(args).map_err(invalid)?;
                if !named(manifest, CapabilityKind::Timers, &name) {
                    return Err("Timer not granted".into());
                }
                let mut state = self.shared.active()?;
                if method == "timers.sleep" {
                    if !(1..=100).contains(&ms) {
                        return Err("Sleep must be 1–100 ms".into());
                    }
                    let (state, _) = self
                        .shared
                        .changed
                        .wait_timeout_while(state, Duration::from_millis(ms), |s| !s.stopped)
                        .unwrap_or_else(|e| e.into_inner());
                    if state.stopped {
                        return Err(STOPPED.into());
                    }
                    return Ok(Value::Bool(true));
                }
                if !(10..=86_400_000).contains(&ms) {
                    return Err("Timer must be 10–86400000 ms".into());
                }
                if state.timers.len() + self.events.len() >= TIMERS {
                    return Err("Timer limit reached".into());
                }
                let id = state.allocate()?;
                if !state.scheduling {
                    let shared = self.shared.clone();
                    std::thread::Builder::new()
                        .name("plugin-timers".into())
                        .spawn(move || {
                            // Let the next timer start a new scheduler after a panic.
                            let ended = caught(|| {
                                shared.schedule();
                                Ok(())
                            });
                            if ended.is_err() {
                                shared.lock().scheduling = false;
                            }
                        })
                        .map_err(|_| "Cannot start plugin timer")?;
                    state.scheduling = true;
                }
                state
                    .timers
                    .insert(id, (Instant::now() + Duration::from_millis(ms), name));
                self.shared.changed.notify_all();
                Ok(json!(id))
            }
            "timers.cancel" => {
                let Cancel { name, id } = serde_json::from_value(args).map_err(invalid)?;
                if !named(manifest, CapabilityKind::Timers, &name) {
                    return Err("Timer not granted".into());
                }
                let mut state = self.shared.active()?;
                let found = state
                    .timers
                    .get(&id)
                    .is_some_and(|(_, owner)| *owner == name);
                if found {
                    state.timers.remove(&id);
                    self.shared.changed.notify_all();
                }
                Ok(Value::Bool(found))
            }
            "workers.run" => {
                let Run {
                    name,
                    source,
                    input,
                } = serde_json::from_value(args).map_err(invalid)?;
                if !named(manifest, CapabilityKind::Workers, &name) {
                    return Err("Worker not granted".into());
                }
                if source.trim().is_empty()
                    || source.len() > MESSAGE
                    || input.to_string().len() > MESSAGE
                {
                    return Err("Invalid worker source or input".into());
                }
                let id = {
                    let mut state = self.shared.active()?;
                    if state.workers.len() >= WORKERS {
                        return Err("Worker limit reached".into());
                    }
                    let id = state.allocate()?;
                    state.workers.insert(id, None);
                    id
                };
                let answer = caught(|| self.run(id, source, input));
                let mut state = self.shared.lock();
                let worker = state.workers.remove(&id);
                let stopped = state.stopped;
                drop(state);
                // Joining the process must not hold the UI's cancellation lock.
                drop(worker);
                if stopped { Err(STOPPED.into()) } else { answer }
            }
            _ => Err("Unknown plugin task method".into()),
        }
    }

    fn run(&self, id: u64, source: String, input: Value) -> Result<Value, String> {
        let module = format!("bay.commands.on('run', (\n{source}\n));");
        let (host, events) =
            PluginHost::spawn(&self.exe, id, &module).map_err(|_| "Could not launch worker")?;
        let host = Arc::new(host);
        self.shared.active()?.workers.insert(id, Some(host.clone()));
        loop {
            match events.recv_blocking().map_err(|_| STOPPED)? {
                // Deny every call, including registrations and nested workers.
                HostEvent::Call { .. } => return Err("Workers cannot call host APIs".into()),
                HostEvent::Failed { .. } | HostEvent::Done { error: Some(_), .. } => {
                    return Err("Worker failed or exceeded its budget".into());
                }
                HostEvent::Done { turn, result, .. } => {
                    if turn.id == 0 {
                        host.send_with_timeout(
                            json!({"kind":"command","id":"run","args":input}),
                            false,
                            Duration::from_millis(200),
                        )?;
                    } else if result.to_string().len() > MESSAGE {
                        return Err("Worker output exceeds 64 KiB".into());
                    } else {
                        return Ok(result);
                    }
                }
            }
        }
    }

    pub fn stop(&self) {
        let mut state = self.shared.lock();
        state.stopped = true;
        state.timers.clear();
        for host in state.workers.values().flatten() {
            host.request_stop();
        }
        self.shared.events.close();
        while self.events.try_recv().is_ok() {}
        self.shared.changed.notify_all();
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn granted() -> Manifest {
        bay_plugins::manifest::check(
            &json!({
                "id":"tasks","name":"Tasks","version":"1","manifestVersion":2,"apiVersion":1,
                "capabilities":[
                    {"kind":"timers","scope":{"type":"named","name":"clock"}},
                    {"kind":"timers","scope":{"type":"named","name":"other"}},
                    {"kind":"workers","scope":{"type":"named","name":"compute"}}
                ]
            })
            .to_string(),
        )
        .unwrap()
    }

    #[test]
    fn worker_reservations_are_visible_only_until_removed() {
        let tasks = Tasks::new(PathBuf::new());
        tasks.shared.lock().workers.insert(7, None);
        assert_eq!(tasks.diagnostics(), ["Worker #7 · launching"]);
        tasks.shared.lock().workers.remove(&7);
        assert!(tasks.diagnostics().is_empty());
    }

    #[test]
    fn a_panicking_scheduler_is_replaced_by_the_next_timer() {
        use crate::plugin_resources::tests::send_will_panic;

        let tasks = Tasks::new(PathBuf::new());
        let grants = granted();
        let set = || tasks.call(&grants, "timers.set", json!({"name":"clock","ms":10}));
        let events = tasks.events();
        send_will_panic(&events);
        let first = set().unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while tasks.shared.lock().scheduling {
            assert!(Instant::now() < until, "The scheduler never ended");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(tasks.events().try_recv().unwrap()["data"]["id"], first);
        let second = set().unwrap();
        assert_eq!(
            tasks.events().recv_blocking().unwrap()["data"]["id"],
            second
        );
    }

    #[test]
    fn a_new_earlier_timer_wakes_the_scheduler_and_cancellation_checks_owner() {
        let tasks = Tasks::new(PathBuf::new());
        let grants = granted();
        let events = tasks.events();
        let later = tasks
            .call(
                &grants,
                "timers.set",
                json!({"name":"clock","ms":86_400_000}),
            )
            .unwrap();
        let earlier = tasks
            .call(&grants, "timers.set", json!({"name":"clock","ms":10}))
            .unwrap();
        assert_eq!(
            events.recv_blocking().unwrap(),
            json!({"name":"timer","data":{"name":"clock","id":earlier}})
        );
        assert_eq!(tasks.counts(), (1, 0));
        for (name, expected) in [("other", false), ("clock", true), ("clock", false)] {
            assert_eq!(
                tasks
                    .call(&grants, "timers.cancel", json!({"name":name,"id":later}))
                    .unwrap(),
                expected
            );
        }
        tasks.stop();
        assert!(events.recv_blocking().is_err());
    }

    #[test]
    fn limits_apply_before_spawn_and_disable_revokes_pending_work() {
        let tasks = Tasks::new(PathBuf::new());
        let grants = granted();
        for (method, args) in [
            ("timers.set", json!({"name":"unknown","ms":100})),
            ("timers.sleep", json!({"name":"clock","ms":101})),
            ("timers.set", json!({"name":"clock","ms":0})),
            ("timers.set", json!({"name":"clock","ms":86_400_001})),
            (
                "timers.set",
                json!({"name":"clock","ms":10,"interval":true}),
            ),
            ("workers.run", json!({"name":"clock","source":"()=>1"})),
            (
                "workers.run",
                json!({"name":"compute","source":"x".repeat(MESSAGE+1)}),
            ),
            (
                "workers.run",
                json!({"name":"compute","source":"x=>x","input":"x".repeat(MESSAGE)}),
            ),
        ] {
            let error = tasks.call(&grants, method, args).unwrap_err();
            assert_ne!(error, "Could not launch worker");
        }
        let schedule = || {
            tasks.call(
                &grants,
                "timers.set",
                json!({"name":"clock","ms":86_400_000}),
            )
        };
        for _ in 0..TIMERS {
            schedule().unwrap();
        }
        assert!(schedule().is_err());
        tasks.stop();
        tasks.stop();
        assert_eq!(tasks.counts(), (0, 0));
        assert!(tasks.events().recv_blocking().is_err());
        assert!(schedule().is_err());
        assert!(
            tasks
                .call(
                    &grants,
                    "workers.run",
                    json!({"name":"compute","source":"x=>x"})
                )
                .is_err()
        );
    }
}
