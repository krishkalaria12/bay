//! What sync needs of the app: its store, Chrome and the saved passwords.

use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bay_engine_api::{Call, Refused, Service};
use bay_state::Browser;
use serde_json::{Map, Value};

use crate::adapters::SavedLogin;

/// A short piece of work on the store, run on the thread that owns it.
pub type StoreWork = Box<dyn FnOnce(&mut Browser) + Send>;

/// An edit to the live Boosts document, committed with its saved and engine copies.
pub type BoostsWork = Box<dyn FnOnce(&mut Map<String, Value>) -> bool + Send>;

/// The app, as sync's thread sees it.
pub trait Host: Send + Sync {
    /// Runs `work` on the store and lets the windows follow. Dropped unrun once the app is going.
    fn on_store(&self, work: StoreWork);
    /// Edits Boosts on the owning thread; false leaves the sync update pending.
    fn change_boosts(&self, work: BoostsWork) -> bool;
    /// An engine call's answer, waited for; `{"error": …}` when it failed. `ask` reads it.
    fn engine(&self, call: Call) -> Value;
    /// The engine profile's saved passwords, as Chrome has them on disk; None when they can't be read now.
    fn logins(&self, profile: &str) -> Option<Vec<SavedLogin>>;
    /// This device's name, as the others show it.
    fn device_name(&self) -> String;
    /// Optional unfinished article position for a public tab.
    fn reading_percent(&self, _tab: &str, _url: &str) -> i32 {
        0
    }
    /// What sync shows of itself changed (`SyncHandle::ui`).
    fn changed(&self);
    /// Now, in milliseconds.
    fn now(&self) -> i64 {
        now_ms()
    }
    /// The app is quitting: work for the store or the network now gets no answer, and sync stops waiting for one.
    fn going(&self) -> bool {
        false
    }
    /// Waits, where Chrome says nothing when it's done.
    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// The system's time, in milliseconds.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// Runs `work` on the store and waits for its answer; None once the app is going.
pub fn on_store<T: Send + 'static>(
    host: &Arc<dyn Host>,
    work: impl FnOnce(&mut Browser) -> T + Send + 'static,
) -> Option<T> {
    if host.going() {
        return None;
    }
    let (answer, answered) = channel();
    host.on_store(Box::new(move |b| {
        let _ = answer.send(work(b));
    }));
    wait(host, || {
        match answered.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => Some(Some(value)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(None),
        }
    })
}

/// One engine call for a profile ("" the default one), its answer waited for.
pub(crate) fn ask<S: Service>(
    host: &Arc<dyn Host>,
    profile: &str,
    service: S,
) -> Result<S::Answer, Refused> {
    S::read(host.engine(service.to(profile)))
}

/// Polls `answer` until it says (Some), or the app is going (None).
pub(crate) fn wait<T>(
    host: &Arc<dyn Host>,
    mut answer: impl FnMut() -> Option<Option<T>>,
) -> Option<T> {
    loop {
        if let Some(value) = answer() {
            return value;
        }
        if host.going() {
            return None;
        }
    }
}

/// This device's name, as the others show it.
pub fn computer_name() -> String {
    // NSHost's localized name, the one earlier versions gave, so a device keeps its name.
    #[cfg(target_os = "macos")]
    #[allow(deprecated)]
    {
        use objc2_foundation::NSHost;
        if let Some(name) = NSHost::currentHost().localizedName() {
            let name = name.to_string();
            if !name.is_empty() {
                return name;
            }
        }
        "This Mac".into()
    }
    #[cfg(not(target_os = "macos"))]
    sysinfo::System::host_name()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "This computer".into())
}

#[cfg(all(test, any(target_os = "windows", target_os = "linux")))]
#[test]
fn sync_uses_the_host_name() {
    if let Some(name) = sysinfo::System::host_name().filter(|name| !name.is_empty()) {
        assert_eq!(computer_name(), name);
    }
}

/// Test instances may use only an HTTP relay on loopback, never a production relay.
pub fn is_local_relay(address: &str) -> bool {
    use url::{Host, Url};
    Url::parse(address).is_ok_and(|url| {
        url.scheme() == "http"
            && match url.host() {
                Some(Host::Domain("localhost")) => true,
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                _ => false,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_policy_reads_the_actual_host_including_ipv6() {
        for address in [
            "http://localhost:8000/",
            "http://127.0.0.1:8000/relay",
            "http://[::1]:8000/",
        ] {
            assert!(is_local_relay(address), "{address}");
        }
        for address in [
            "http://localhost:pw@remote.example/",
            "https://localhost/",
            "http://remote.example/",
            "http://localhost.remote.example/",
            "not a URL",
        ] {
            assert!(!is_local_relay(address), "{address}");
        }
    }
}
