//! What sync needs of the app: its store, Chrome and the saved passwords.

use std::sync::Arc;
use std::sync::mpsc::channel;

use bay_state::Browser;
use serde_json::Value;

use crate::adapters::SavedLogin;

/// A short piece of work on the store, run on the thread that owns it.
pub type StoreWork = Box<dyn FnOnce(&mut Browser) + Send>;

/// The app, as sync's thread sees it.
pub trait Host: Send + Sync {
    /// Runs `work` on the store and lets the windows follow. Dropped unrun once the app is going.
    fn on_store(&self, work: StoreWork);
    /// An engine call's answer (bay_engine_api), waited for; `{"error": …}` when it failed.
    fn engine(&self, name: &str, profile: &str, args: Value) -> Value;
    /// The engine profile's saved passwords, as Chrome has them on disk; None when they can't be read now.
    fn logins(&self, profile: &str) -> Option<Vec<SavedLogin>>;
    /// This device's name, as the others show it.
    fn device_name(&self) -> String;
    /// What sync shows of itself changed (`SyncHandle::ui`).
    fn changed(&self);
    /// Now, in milliseconds.
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
    }
    /// Waits, where Chrome says nothing when it's done.
    fn pause(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Runs `work` on the store and waits for its answer; None once the app is going.
pub fn on_store<T: Send + 'static>(
    host: &Arc<dyn Host>,
    work: impl FnOnce(&mut Browser) -> T + Send + 'static,
) -> Option<T> {
    let (answer, answered) = channel();
    host.on_store(Box::new(move |b| {
        let _ = answer.send(work(b));
    }));
    answered.recv().ok()
}
