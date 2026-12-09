//! Host-loop bookkeeping, kept independent of GPUI and Linux for lifecycle tests.

use std::{cell::Cell, cmp::Ordering, collections::BinaryHeap, time::Instant};

pub(crate) const HOST_DISPATCH_LIMIT: usize = 1024;

/// The attached loop's lifecycle. Quitting GPUI never quits the host process loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxHostStatus {
    /// The host may register readiness, but must launch the application before dispatching.
    Created,
    /// The launch callback has started and the host may dispatch work.
    Running,
    /// GPUI requested shutdown. Dispatch retries the quit callback until it accepts shutdown.
    StopRequested,
    /// Dispatch does no more work. The host must remove its readiness/deadline watches.
    Stopped,
}

pub(crate) struct HostDispatch(Cell<bool>);

impl HostDispatch {
    pub(crate) fn new() -> Self {
        Self(Cell::new(false))
    }

    pub(crate) fn enter(&self) -> Option<HostDispatchGuard<'_>> {
        if self.0.replace(true) {
            return None;
        }
        Some(HostDispatchGuard(&self.0))
    }
}

pub(crate) struct HostDispatchGuard<'a>(&'a Cell<bool>);

impl Drop for HostDispatchGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

pub(crate) struct HostLifecycle(LinuxHostStatus);

impl HostLifecycle {
    pub(crate) fn new() -> Self {
        Self(LinuxHostStatus::Created)
    }

    pub(crate) fn status(&self) -> LinuxHostStatus {
        self.0
    }

    pub(crate) fn start(&mut self) -> bool {
        if self.0 != LinuxHostStatus::Created {
            return false;
        }
        self.0 = LinuxHostStatus::Running;
        true
    }

    pub(crate) fn request_stop(&mut self) {
        if self.0 != LinuxHostStatus::Stopped {
            self.0 = LinuxHostStatus::StopRequested;
        }
    }

    pub(crate) fn finish_stop(&mut self) -> bool {
        if self.0 != LinuxHostStatus::StopRequested {
            return false;
        }
        self.0 = LinuxHostStatus::Stopped;
        true
    }
}

struct Deadline<T> {
    at: Instant,
    value: T,
}

impl<T> PartialEq for Deadline<T> {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
    }
}

impl<T> Eq for Deadline<T> {}

impl<T> PartialOrd for Deadline<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for Deadline<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        other.at.cmp(&self.at)
    }
}

pub(crate) struct HostDeadlines<T>(BinaryHeap<Deadline<T>>);

impl<T> HostDeadlines<T> {
    pub(crate) fn new() -> Self {
        Self(BinaryHeap::new())
    }

    pub(crate) fn insert(&mut self, at: Instant, value: T) {
        self.0.push(Deadline { at, value });
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.0.peek().map(|entry| entry.at)
    }

    /// Takes a snapshot so a runnable that schedules more work yields to the host first.
    pub(crate) fn take_due(&mut self, now: Instant, limit: usize) -> Vec<T> {
        let mut due = Vec::new();
        while due.len() < limit && self.next_deadline().is_some_and(|at| at <= now) {
            if let Some(entry) = self.0.pop() {
                due.push(entry.value);
            }
        }
        due
    }
}

