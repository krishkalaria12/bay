//! A plugin generation owns all its resource handles. No plugin can select a
//! different owner, storage base or profile through the request payload.
pub mod inspector;
use crate::{plugin_child::Processes, plugin_net::Network, plugin_policy, plugin_tasks::Tasks};
use bay_plugins::{
    capabilities::{CapabilityKind as Kind, ClipboardAccess, Scope},
    disk::Disk,
    manifest::Manifest,
};
use serde_json::Value;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

static CAUGHT: AtomicU64 = AtomicU64::new(0);

/// Makes a panic an error for whoever waits on `work`. Left alone, it would end Bay from the app's executor.
pub(crate) fn caught<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        CAUGHT.fetch_add(1, Ordering::Relaxed);
        Err("Plugin operation failed".into())
    })
}

/// How many plugin operations panicked in this process since the last call.
pub fn take_caught() -> u64 {
    CAUGHT.swap(0, Ordering::Relaxed)
}

pub struct Resources {
    manifest: Manifest,
    stopped: AtomicBool,
    disk: Disk,
    network: Network,
    processes: Processes,
    pub tasks: Tasks,
}

impl Resources {
    pub fn new(manifest: Manifest, profile: &str, base: PathBuf, executable: PathBuf) -> Self {
        Self {
            disk: Disk::new(base, &manifest.id, profile),
            manifest,
            stopped: AtomicBool::new(false),
            network: Network::default(),
            processes: Processes::default(),
            tasks: Tasks::new(executable),
        }
    }

    pub fn stop(&self) {
        if !self.stopped.swap(true, Ordering::AcqRel) {
            self.processes.stop();
            self.disk.stop();
            self.tasks.stop();
            self.network.stop();
        }
    }

    pub fn active(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
    }

    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let (timers, workers) = self.tasks.counts();
        (
            timers,
            workers,
            self.processes.count(),
            self.network.count(),
        )
    }

    pub fn diagnostics(&self) -> Vec<String> {
        let mut rows = self.tasks.diagnostics();
        rows.extend(self.processes.diagnostics());
        rows.extend(self.network.diagnostics());
        rows
    }

    pub fn folder_prompt(&self, name: &str) -> String {
        use bay_plugins::capabilities::RootAccess;
        let actions = self
            .manifest
            .capabilities
            .iter()
            .flatten()
            .filter_map(|c| {
                let Scope::Root { name: root, access } = &c.scope else {
                    return None;
                };
                (root == name).then_some(match access {
                    RootAccess::Read => "read files",
                    RootAccess::Write => "create or replace files",
                    RootAccess::Watch => "check files for changes",
                })
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Allow {} to use this folder as “{name}” until the plugin stops? It can {actions}.",
            self.manifest.id
        )
    }

    pub fn grant(&self, name: &str, path: PathBuf) -> Result<(), String> {
        self.authorize("files.pick", name, true)?;
        caught(|| self.disk.grant(name, path))
    }

    /// Native calls also require this check in the parent before opening a
    /// picker, touching the clipboard or queuing work in the keychain.
    pub fn authorize(&self, method: &str, name: &str, activated: bool) -> Result<(), String> {
        if !self.active() || self.manifest.manifest_version != 2 {
            return Err("Plugin stopped".into());
        }
        let mut caps = self.manifest.capabilities.iter().flatten();
        let allowed = match method {
            "files.pick" => {
                activated
                    && !matches!(name, "private" | "profile" | "")
                    && caps.any(|c| matches!(&c.scope,Scope::Root{name:n,..} if n==name))
            }
            "clipboard.read" | "clipboard.write" => {
                activated
                    && caps.any(|c| {
                        matches!(
                            (&c.scope, method),
                            (
                                Scope::Clipboard {
                                    access: ClipboardAccess::Read
                                },
                                "clipboard.read"
                            ) | (
                                Scope::Clipboard {
                                    access: ClipboardAccess::Write
                                },
                                "clipboard.write"
                            )
                        )
                    })
            }
            "secrets.get" | "secrets.set" | "secrets.delete" => {
                plugin_policy::named(&self.manifest, Kind::Secrets, name)
            }
            "process.spawn" => activated,
            _ => true,
        };
        allowed
            .then_some(())
            .ok_or_else(|| "Missing resource grant or user activation".into())
    }

    /// Blocking adapters run on the parent's background executor.
    pub fn call(&self, method: &str, args: Value, activated: bool) -> Result<Value, String> {
        self.authorize(method, args["name"].as_str().unwrap_or_default(), activated)?;
        caught(|| match method.split_once('.').map(|p| p.0) {
            Some("files" | "storage") => self.disk.call(&self.manifest, method, args),
            Some("network") => self.network.call(&self.manifest, method, args),
            Some("process") => self.processes.call(&self.manifest, method, args),
            Some("workers" | "timers") => self.tasks.call(&self.manifest, method, args),
            _ => Err("Unknown resource operation".into()),
        })
    }
}

impl Drop for Resources {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::mem::ManuallyDrop;
    use std::sync::Arc;
    use std::task::{Context, Wake, Waker};
    #[cfg(unix)]
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };

    #[cfg(unix)]
    pub(crate) fn poison<T: Send>(mutex: &Mutex<T>) {
        std::thread::scope(|s| {
            let held = s.spawn(|| {
                let _held = mutex.lock();
                panic!("while holding the lock");
            });
            assert!(held.join().is_err());
        });
        assert!(mutex.is_poisoned());
    }

    /// The thread that sends the next event panics while it wakes this receiver.
    pub(crate) fn send_will_panic<T>(events: &async_channel::Receiver<T>) {
        struct Panics;
        impl Wake for Panics {
            fn wake(self: Arc<Self>) {
                panic!("while sending an event");
            }
        }
        // Leaked, as the channel cannot remove a receiver whose wake panicked.
        let event = Box::leak(Box::new(events.clone()));
        let mut event = ManuallyDrop::new(Box::pin(event.recv()));
        let waker = Waker::from(Arc::new(Panics));
        assert!(
            event
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
    }

    #[cfg(unix)]
    pub(crate) fn assert_exits(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(4);
        // SAFETY: signal zero only tests PID existence. A reaped child has none.
        while unsafe { libc::kill(pid as i32, 0) } == 0 {
            assert!(Instant::now() < deadline, "The process still runs");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn user_gestures_and_generation_shutdown_gate_resources() {
        let dir = tempfile::tempdir().unwrap();
        let m = bay_plugins::manifest::check(
            &json!({
                "manifestVersion":2,"apiVersion":1,"id":"demo","name":"Demo","version":"1.0.0",
                "capabilities":[
                    {"kind":"clipboard","scope":{"type":"clipboard","access":"read"}},
                    {"kind":"files","scope":{"type":"root","name":"docs","access":"read"}},
                    {"kind":"secrets","scope":{"type":"named","name":"key"}}
                ]
            })
            .to_string(),
        )
        .unwrap();
        assert!(inspector::private(&m));
        assert!(!inspector::status(&m, "hunter2").contains("hunter2"));
        let r = Resources::new(m, "profile", dir.path().join("data"), PathBuf::new());
        assert!(r.authorize("clipboard.read", "", true).is_ok());
        assert!(r.authorize("clipboard.write", "", true).is_err());
        assert!(r.authorize("secrets.get", "key", false).is_ok());
        assert!(r.authorize("secrets.get", "other", true).is_err());
        assert!(r.authorize("files.pick", "docs", true).is_ok());
        assert!(r.folder_prompt("docs").contains("read files"));
        assert!(!r.folder_prompt("docs").contains("replace"));
        assert!(r.authorize("files.pick", "other", true).is_err());
        for method in ["files.pick", "process.spawn", "clipboard.read"] {
            assert!(r.authorize(method, "docs", false).is_err());
        }
        r.call("storage.set", json!({"key":"a","value":1}), false)
            .unwrap();
        r.stop();
        assert!(r.call("storage.get", json!({"key":"a"}), true).is_err());
        assert!(r.authorize("secrets.get", "key", true).is_err());
    }
}
