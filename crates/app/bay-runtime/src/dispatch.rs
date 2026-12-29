use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

type QuitChannel = (async_channel::Sender<()>, async_channel::Receiver<()>);

/// Even generations accept work; quitting invalidates every outstanding ticket.
#[derive(Default)]
pub struct DispatchEpoch {
    epoch: AtomicU64,
    quit: Mutex<Option<QuitChannel>>,
}

impl DispatchEpoch {
    pub const fn new() -> Self {
        Self {
            epoch: AtomicU64::new(0),
            quit: Mutex::new(None),
        }
    }

    pub fn ticket(&self) -> Option<u64> {
        let epoch = self.epoch.load(Ordering::SeqCst);
        (epoch & 1 == 0).then_some(epoch)
    }

    pub fn accepts(&self, ticket: u64) -> bool {
        self.ticket() == Some(ticket)
    }

    pub fn going(&self) -> bool {
        self.ticket().is_none()
    }

    /// Wakes pending network requests without polling or waiting for the main loop.
    /// All clones see the channel close, including when quit is promptly cancelled.
    pub fn cancelled(&self, ticket: u64) -> Option<impl Future<Output = ()> + use<>> {
        let mut quit = self.quit.lock().unwrap();
        if !self.accepts(ticket) {
            return None;
        }
        let (_, rx) = quit.get_or_insert_with(|| async_channel::bounded(1));
        let rx = rx.clone();
        Some(async move {
            let _ = rx.recv().await;
        })
    }

    pub fn prepare_quit(&self) {
        self.epoch.fetch_or(1, Ordering::SeqCst);
        let previous = self.quit.lock().unwrap().take();
        drop(previous);
    }

    pub fn resume(&self) {
        let _ = self
            .epoch
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |epoch| {
                (epoch & 1 != 0).then(|| epoch.wrapping_add(1))
            });
    }
}

#[cfg(test)]
mod tests {
    use super::DispatchEpoch;

    #[test]
    fn quitting_releases_all_requests_even_across_immediate_resume() {
        use std::task::{Context, Waker};

        let epoch = DispatchEpoch::new();
        let ticket = epoch.ticket().unwrap();
        let mut requests: Vec<_> = (0..16)
            .map(|_| Box::pin(epoch.cancelled(ticket).unwrap()))
            .collect();
        let mut cx = Context::from_waker(Waker::noop());
        assert!(requests[0].as_mut().poll(&mut cx).is_pending());
        epoch.prepare_quit();
        assert!(epoch.cancelled(ticket).is_none());
        epoch.resume();
        assert!(epoch.cancelled(ticket).is_none());
        for mut request in requests {
            assert!(request.as_mut().poll(&mut cx).is_ready());
        }
        let fresh = epoch.cancelled(epoch.ticket().unwrap()).unwrap();
        assert!(std::pin::pin!(fresh).poll(&mut cx).is_pending());
    }

    #[test]
    fn quit_cancellation_does_not_revive_queued_work() {
        let epoch = DispatchEpoch::new();
        let queued = epoch.ticket().unwrap();
        epoch.prepare_quit();
        assert!(epoch.going());
        assert!(!epoch.accepts(queued));
        epoch.resume();
        assert!(!epoch.accepts(queued));
        assert!(epoch.accepts(epoch.ticket().unwrap()));
        let resumed = epoch.ticket().unwrap();
        epoch.resume();
        assert!(epoch.accepts(resumed));
    }
}
