//! A Linux platform whose UI event loop belongs to the embedding process.

use std::{
    cell::RefCell,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    rc::Rc,
    time::Instant,
};

use anyhow::Context as _;
use calloop::{LoopHandle, channel};
use gpui::{Platform, RunnableVariant};

pub use super::host_schedule::LinuxHostStatus;
use super::{
    dispatcher::TimerAfter,
    host_schedule::{HostDeadlines, HostDispatch, HostDispatchGuard, HostLifecycle},
    platform::LinuxPlatform,
};

/// What the host must watch before yielding its UI thread.
///
/// Watch `readiness` for **level-triggered readability**, without reading from or closing it.
/// It is a duplicate of calloop's poll FD, not a display-server or Ozone FD. When readable,
/// invoke [`LinuxHostDriver::dispatch`] on the creating UI thread. Replace the host's one-shot
/// timer with `deadline`, or cancel that timer when it is `None`. An expired deadline means
/// post a dispatch now. After every dispatch, fetch a fresh registration before yielding.
/// Queue sends also make the FD readable, including insertion of a new earlier timer.
///
/// Remove both watches on `Stopped` and before dropping the driver. A one-shot FD watcher
/// must rearm after every dispatch, including when the FD remains readable. Do not use an
/// edge-only watcher: dispatch intentionally yields after one turn while work may remain.
pub struct LinuxHostRegistration<'a> {
    /// Borrowed for the driver's lifetime. The host must not consume the FD's events itself.
    pub readiness: BorrowedFd<'a>,
    /// The earliest registered GPUI timer, measured on Rust's monotonic clock.
    pub deadline: Option<Instant>,
    /// Whether the host should continue driving this application.
    pub status: LinuxHostStatus,
}

/// Drives an explicitly headless Linux GPUI platform from Chromium's UI scheduler.
///
/// Create, launch, inspect, dispatch, shut down and drop on the same UI thread. This type
/// and its platform are neither `Send` nor `Sync`. Calls must not reenter dispatch or launch.
/// Keep the returned platform and `Application::run_embedded`'s handle alive with this driver.
/// `Platform::run` invokes the launch callback once and returns; it never runs a nested loop.
///
/// This mode never detects a display server, consumes `WAYLAND_SOCKET`, creates a Wayland/X11
/// connection or acquires a native surface role. Headless windows perform layout without
/// drawing. External host windows still fail explicitly; renderer/window attachment needs
/// a separate platform window implementation and an Aura-owned composition contract.
pub struct LinuxHostDriver {
    platform: Rc<LinuxPlatform>,
    readiness: OwnedFd,
}

impl LinuxHostDriver {
    /// Creates the executors, system helpers and nonblocking loop on the host UI thread.
    pub fn new() -> anyhow::Result<Self> {
        let platform = Rc::new(LinuxPlatform::new_attached()?);
        let readiness = platform.duplicate_poll_fd()?;
        Ok(Self {
            platform,
            readiness,
        })
    }

    /// Use with `Application::with_platform`, then retain its `run_embedded` handle.
    pub fn platform(&self) -> Rc<dyn Platform> {
        self.platform.clone()
    }

    /// Returns the current readiness/deadline watches without processing work.
    pub fn registration(&self) -> LinuxHostRegistration<'_> {
        let attached = self.platform.attached.as_ref().expect("attached platform");
        let status = attached.lifecycle.borrow().status();
        let deadline = match status {
            LinuxHostStatus::Running => attached.deadlines.borrow().next_deadline(),
            LinuxHostStatus::StopRequested => Some(Instant::now()),
            LinuxHostStatus::Created | LinuxHostStatus::Stopped => None,
        };
        LinuxHostRegistration {
            readiness: self.readiness.as_fd(),
            deadline,
            status,
        }
    }

    /// Processes one zero-timeout calloop turn and a bounded snapshot of due timers, then yields.
    ///
    /// Call for FD readability or a due deadline. This also runs foreground idle callbacks.
    /// At most 1024 foreground runnables and 1024 due timers execute per turn. Remaining work
    /// keeps readiness or an expired deadline set. A timer's runnable executes on this UI
    /// thread; work it schedules wakes the loop again.
    /// Returns an error before launch or on reentry, and propagates calloop dispatch errors.
    /// Once stopped, stale host callbacks return `Stopped` without executing more work.
    pub fn dispatch(&self) -> anyhow::Result<LinuxHostStatus> {
        self.platform.dispatch_attached()
    }

    /// Requests GPUI shutdown without quitting the host loop.
    ///
    /// Keep the application handle alive through this call. Once `Stopped`, remove host
    /// watches and drop the application, driver and platform on the creating UI thread.
    /// If the quit callback defers shutdown, keep driving until it accepts. Call outside
    /// application borrows. Ordinary GPUI `quit` also wakes readiness to request shutdown.
    pub fn shutdown(&self) -> anyhow::Result<LinuxHostStatus> {
        self.platform.quit();
        self.dispatch()
    }
}

pub(super) struct AttachedLoop {
    pub(super) lifecycle: RefCell<HostLifecycle>,
    pub(super) deadlines: Rc<RefCell<HostDeadlines<RunnableVariant>>>,
    dispatching: HostDispatch,
    pub(super) sources: RefCell<Vec<calloop::RegistrationToken>>,
}

impl AttachedLoop {
    pub(super) fn new(
        handle: &LoopHandle<'static, ()>,
    ) -> anyhow::Result<(Self, channel::Sender<TimerAfter>)> {
        let deadlines = Rc::new(RefCell::new(HostDeadlines::new()));
        let (sender, receiver) = channel::channel::<TimerAfter>();
        let timer_token = handle
            .insert_source(receiver, {
                let deadlines = deadlines.clone();
                move |event, _, _| {
                    if let channel::Event::Msg(timer) = event {
                        deadlines
                            .borrow_mut()
                            .insert(timer.deadline, timer.runnable);
                    }
                }
            })
            .map_err(|error| anyhow::anyhow!("failed to register attached timers: {error}"))?;
        Ok((
            Self {
                lifecycle: RefCell::new(HostLifecycle::new()),
                deadlines,
                dispatching: HostDispatch::new(),
                sources: RefCell::new(vec![timer_token]),
            },
            sender,
        ))
    }

    pub(super) fn enter(&self) -> anyhow::Result<HostDispatchGuard<'_>> {
        self.dispatching
            .enter()
            .context("attached Linux loop reentry")
    }

    pub(super) fn remove_sources(&self, handle: &LoopHandle<'static, ()>) {
        let sources = std::mem::take(&mut *self.sources.borrow_mut());
        for token in sources {
            handle.remove(token);
        }
        // Drop scheduled work outside the RefCell borrow in case destruction schedules work.
        let deadlines = std::mem::replace(&mut *self.deadlines.borrow_mut(), HostDeadlines::new());
        drop(deadlines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    // These exercise native calloop/platform creation and are intentionally deferred to Linux.
    #[test]
    fn launch_returns_to_the_host_and_reentrant_dispatch_is_rejected() -> anyhow::Result<()> {
        let driver = Rc::new(LinuxHostDriver::new()?);
        assert!(driver.dispatch().is_err());
        let launched = Rc::new(Cell::new(false));
        driver.platform().run(Box::new({
            let driver = driver.clone();
            let launched = launched.clone();
            move || {
                assert!(driver.dispatch().is_err());
                launched.set(true);
            }
        }));
        assert!(launched.get());
        assert_eq!(driver.registration().status, LinuxHostStatus::Running);
        assert!(driver.platform().graphical_environment().is_none());
        assert!(driver.platform().displays().is_empty());
        assert_eq!(driver.shutdown()?, LinuxHostStatus::Stopped);
        Ok(())
    }

    #[test]
    fn a_deferred_quit_is_retried_and_accepted_shutdown_does_no_more_work() -> anyhow::Result<()> {
        let driver = LinuxHostDriver::new()?;
        let quits = Rc::new(Cell::new(0));
        driver.platform().on_quit(Box::new({
            let quits = quits.clone();
            move || {
                quits.set(quits.get() + 1);
                quits.get() == 2
            }
        }));
        driver.platform().run(Box::new(|| {}));
        assert_eq!(driver.shutdown()?, LinuxHostStatus::StopRequested);
        assert!(driver.registration().deadline.is_some());
        assert_eq!(driver.dispatch()?, LinuxHostStatus::Stopped);
        assert_eq!(driver.dispatch()?, LinuxHostStatus::Stopped);
        assert_eq!(quits.get(), 2);
        assert!(driver.registration().deadline.is_none());
        Ok(())
    }
}
