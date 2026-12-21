//! What sync needs of the app: its store, Chrome and the saved passwords.

use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bay_state::Browser;
use serde_json::{Map, Value};

use crate::adapters::SavedLogin;

/// A short piece of work on the store, run on the thread that owns it.
pub type StoreWork = Box<dyn FnOnce(&mut Browser) + Send>;

/// An edit to the live Boosts document, committed with its saved and engine copies.
pub type BoostsWork = Box<dyn FnOnce(&mut Map<String, Value>) -> bool + Send>;

/// The app, as sync's thread sees it.
pub trait Host: Send + Sync {
    fn on_store(&self, work: StoreWork);
    fn change_boosts(&self, work: BoostsWork) -> bool;
    fn engine(&self, name: &str, profile: &str, args: Value) -> Value;
    fn logins(&self, profile: &str) -> Option<Vec<SavedLogin>>;
    fn device_name(&self) -> String;
    fn changed(&self);
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
    }
    fn going(&self) -> bool {
        false
    }
    fn pause(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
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
    loop {
        match answered.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => return Some(value),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if host.going() => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// This device's name, as the others show it (Host.current().localizedName); "This Mac" when there's none.
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    #[allow(deprecated)]
    if let Some(name) = objc2_foundation::NSHost::currentHost()
        .localizedName()
        .map(|n| n.to_string())
        .filter(|n| !n.is_empty())
    {
        return name;
    }
    "This Mac".into()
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
