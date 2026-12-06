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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn nested_dispatch_is_rejected_and_the_next_host_turn_is_allowed() {
        let dispatch = HostDispatch::new();
        let turn = dispatch.enter().unwrap();
        assert!(dispatch.enter().is_none());
        assert!(dispatch.enter().is_none());
        drop(turn);
        assert!(dispatch.enter().is_some());
    }

    #[test]
    fn unwinding_releases_the_dispatch_guard() {
        let dispatch = HostDispatch::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _turn = dispatch.enter().unwrap();
            panic!("application callback panicked");
        }));
        assert!(result.is_err());
        assert!(dispatch.enter().is_some());
    }

    #[test]
    fn launch_and_accepted_shutdown_are_each_once() {
        let mut lifecycle = HostLifecycle::new();
        assert_eq!(lifecycle.status(), LinuxHostStatus::Created);
        assert!(!lifecycle.finish_stop());
        assert!(lifecycle.start());
        assert!(!lifecycle.start());
        lifecycle.request_stop();
        lifecycle.request_stop();
        assert_eq!(lifecycle.status(), LinuxHostStatus::StopRequested);
        assert!(lifecycle.finish_stop());
        lifecycle.request_stop();
        assert!(!lifecycle.finish_stop());
        assert!(!lifecycle.start());
        assert_eq!(lifecycle.status(), LinuxHostStatus::Stopped);
    }

    #[test]
    fn shutdown_before_launch_cannot_restart_the_loop() {
        let mut lifecycle = HostLifecycle::new();
        lifecycle.request_stop();
        assert!(!lifecycle.start());
        assert!(lifecycle.finish_stop());
        assert_eq!(lifecycle.status(), LinuxHostStatus::Stopped);
    }

    #[test]
    fn deadlines_are_exact_and_a_new_earlier_deadline_replaces_the_wait() {
        let now = Instant::now();
        let early = now + Duration::from_secs(1);
        let late = now + Duration::from_secs(10);
        let mut deadlines = HostDeadlines::new();
        assert_eq!(deadlines.next_deadline(), None);
        deadlines.insert(late, "late");
        assert_eq!(deadlines.next_deadline(), Some(late));
        deadlines.insert(early, "early");
        assert_eq!(deadlines.next_deadline(), Some(early));
        assert!(deadlines.take_due(now, HOST_DISPATCH_LIMIT).is_empty());
        assert_eq!(
            deadlines.take_due(early, HOST_DISPATCH_LIMIT),
            vec!["early"]
        );
        assert_eq!(deadlines.next_deadline(), Some(late));
        assert_eq!(deadlines.take_due(late, HOST_DISPATCH_LIMIT), vec!["late"]);
        assert_eq!(deadlines.next_deadline(), None);
    }

    #[test]
    fn overdue_and_equal_deadlines_are_delivered_once_without_ordering_payloads() {
        struct Payload;
        let now = Instant::now();
        let mut deadlines = HostDeadlines::new();
        deadlines.insert(now - Duration::from_secs(1), Payload);
        deadlines.insert(now, Payload);
        deadlines.insert(now, Payload);
        assert_eq!(deadlines.take_due(now, HOST_DISPATCH_LIMIT).len(), 3);
        assert!(deadlines.take_due(now, HOST_DISPATCH_LIMIT).is_empty());
    }

    #[test]
    fn new_work_waits_for_the_next_dispatch_snapshot() {
        let now = Instant::now();
        let mut deadlines = HostDeadlines::new();
        deadlines.insert(now, 1);
        let due = deadlines.take_due(now, HOST_DISPATCH_LIMIT);
        deadlines.insert(now, 2);
        assert_eq!(due, vec![1]);
        assert_eq!(deadlines.take_due(now, HOST_DISPATCH_LIMIT), vec![2]);
    }

    #[test]
    fn a_due_backlog_yields_with_an_immediate_deadline_for_the_next_turn() {
        let now = Instant::now();
        let mut deadlines = HostDeadlines::new();
        for _ in 0..HOST_DISPATCH_LIMIT + 1 {
            deadlines.insert(now, ());
        }
        assert_eq!(
            deadlines.take_due(now, HOST_DISPATCH_LIMIT).len(),
            HOST_DISPATCH_LIMIT
        );
        assert_eq!(deadlines.next_deadline(), Some(now));
        assert_eq!(deadlines.take_due(now, HOST_DISPATCH_LIMIT).len(), 1);
        assert_eq!(deadlines.next_deadline(), None);
    }
}
