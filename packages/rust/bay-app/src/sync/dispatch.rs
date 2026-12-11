use std::sync::atomic::{AtomicU64, Ordering};

/// Even generations accept work; quitting invalidates every outstanding ticket.
#[derive(Default)]
pub struct DispatchEpoch(AtomicU64);

impl DispatchEpoch {
    pub const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    pub fn ticket(&self) -> Option<u64> {
        let epoch = self.0.load(Ordering::SeqCst);
        (epoch & 1 == 0).then_some(epoch)
    }

    pub fn accepts(&self, ticket: u64) -> bool {
        self.ticket() == Some(ticket)
    }

    pub fn going(&self) -> bool {
        self.ticket().is_none()
    }

    pub fn prepare_quit(&self) {
        self.0.fetch_or(1, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        let _ = self
            .0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |epoch| {
                (epoch & 1 != 0).then(|| epoch.wrapping_add(1))
            });
    }
}

#[cfg(test)]
mod tests {
    use super::DispatchEpoch;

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
