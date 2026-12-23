//! Live push event publishing for `bay-app` over `BayControl.sock`.
//!
//! Diffs `Shell` store mutations via `StoreEventTracker` and emits direct engine/app lifecycle
//! notifications to all matching `events.subscribe` connections in <5 ms without polling.

use bay_runtime::control::{LifecycleEvent, StoreEventTracker};
use gpui::{App, Entity};
use serde_json::Value;

use crate::app::Shell;

use super::with;

/// Notes the store as it is now; the next change is compared with it.
pub(super) fn seed(shell: &Entity<Shell>, cx: &mut App) {
    let mut tracker = StoreEventTracker::new();
    tracker.seed(&shell.read(cx).store);
    with(cx, |s| s.socket.set_tracker(tracker));
}

/// Pushes the public lifecycle events of the latest store change to `BayControl.sock` subscribers. Costs nothing
/// while there are none.
pub(super) fn on_store_changed(shell: &Entity<Shell>, cx: &mut App) {
    let Some(mut tracker) = with(cx, |s| s.socket.take_tracker()).flatten() else {
        return;
    };
    let events = tracker.diff(&shell.read(cx).store);
    with(cx, |s| {
        s.socket.set_tracker(tracker);
        for event in &events {
            s.socket.publish_event(event);
        }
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
