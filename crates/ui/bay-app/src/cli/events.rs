//! Live push event publishing for `bay-app` over `BayControl.sock`.
//!
//! Diffs `Shell` store mutations via `StoreEventTracker` and emits direct engine/app lifecycle
//! notifications to all matching `events.subscribe` connections in <5 ms without polling.

use bay_runtime::control::LifecycleEvent;
use gpui::{App, Entity};
use serde_json::Value;

use crate::app::Shell;

use super::with;

/// Seeds the event tracker from the current `Browser` store on startup.
pub(super) fn seed(shell: &Entity<Shell>, cx: &mut App) {
    let browser = shell.read(cx).store.clone();
    with(cx, |s| {
        s.socket.seed_events(&browser);
    });
}

/// Diffs the latest `Shell` store snapshot and pushes any newly occurred public lifecycle events
/// directly to subscribed `BayControl.sock` clients.
pub(super) fn on_store_changed(shell: &Entity<Shell>, cx: &mut App) {
    let browser = shell.read(cx).store.clone();
    with(cx, |s| {
        s.socket.diff_and_publish(&browser);
    });
}

/// Publishes an out-of-band lifecycle event (`tab.crashed`, `media.started`, `media.stopped`,
/// `app.*`, `system.*`, `user.*`) directly to matching subscribers.
pub(super) fn emit(event: &str, payload: Value, cx: &mut App) {
    let ev = LifecycleEvent::new(event, payload);
    with(cx, |s| {
        s.socket.publish_event(&ev);
    });
}
