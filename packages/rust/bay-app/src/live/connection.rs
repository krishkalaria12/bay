//! A connection keeps its FIFO secret-store slot until the UI accepts or cancels it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Receiver;

#[derive(Clone, Default)]
pub struct Attempt(Arc<AtomicU8>);

impl Attempt {
    pub fn active(&self) -> bool {
        self.0.load(Ordering::SeqCst) == 0
    }

    pub fn cancel(&self) {
        let _ = self
            .0
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
    }

    pub fn commit(&self) -> bool {
        self.0
            .compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SecretCommit {
    Committed,
    Cancelled,
    Failed,
    RollbackFailed,
}

/// `ready` sends the prepared result to the UI. A missing decision always restores the previous secret.
pub fn prepare_secret(
    attempt: &Attempt,
    secret: &str,
    read: impl FnOnce() -> Result<Option<String>, ()>,
    mut write: impl FnMut(Option<&str>) -> bool,
    ready: impl FnOnce() -> bool,
    decision: Receiver<bool>,
) -> SecretCommit {
    if !attempt.active() {
        return SecretCommit::Cancelled;
    }
    let Ok(previous) = read() else {
        return SecretCommit::Failed;
    };
    if !attempt.active() {
        return SecretCommit::Cancelled;
    }
    if !write(Some(secret)) {
        return SecretCommit::Failed;
    }
    if ready() && decision.recv() == Ok(true) {
        return SecretCommit::Committed;
    }
    if write(previous.as_deref()) {
        SecretCommit::Cancelled
    } else {
        SecretCommit::RollbackFailed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::mpsc::channel;

    #[test]
    fn cancellation_after_the_write_restores_the_previous_secret_before_the_slot_returns() {
        let attempt = Attempt::default();
        let saved = RefCell::new(Some("old".to_owned()));
        let (decide, decision) = channel();
        let result = prepare_secret(
            &attempt,
            "new",
            || Ok(saved.borrow().clone()),
            |value| {
                *saved.borrow_mut() = value.map(str::to_owned);
                true
            },
            || {
                attempt.cancel();
                decide.send(false).unwrap();
                true
            },
            decision,
        );
        assert_eq!(result, SecretCommit::Cancelled);
        assert_eq!(saved.borrow().as_deref(), Some("old"));
        assert!(!attempt.commit());
    }

    #[test]
    fn cancelled_queued_writes_and_unreadable_previous_secrets_are_untouched() {
        let attempt = Attempt::default();
        attempt.cancel();
        let replacement = Attempt::default();
        assert!(!attempt.same(&replacement));
        assert!(replacement.same(&replacement.clone()) && replacement.active());
        let (_, decision) = channel();
        assert_eq!(
            prepare_secret(
                &attempt,
                "new",
                || panic!("cancelled"),
                |_| panic!("cancelled"),
                || false,
                decision
            ),
            SecretCommit::Cancelled
        );
        let (_, decision) = channel();
        assert_eq!(
            prepare_secret(
                &Attempt::default(),
                "new",
                || Err(()),
                |_| panic!("unreadable"),
                || false,
                decision
            ),
            SecretCommit::Failed
        );
    }

    #[test]
    fn a_missing_decision_rolls_back_and_committed_attempts_ignore_later_cancel() {
        let saved = RefCell::new(None);
        let (decide, decision) = channel();
        drop(decide);
        assert_eq!(
            prepare_secret(
                &Attempt::default(),
                "new",
                || Ok(None),
                |value| {
                    *saved.borrow_mut() = value.map(str::to_owned);
                    true
                },
                || true,
                decision
            ),
            SecretCommit::Cancelled
        );
        assert_eq!(*saved.borrow(), None);
        let attempt = Attempt::default();
        assert!(attempt.commit());
        attempt.cancel();
        assert!(!attempt.active());
        assert!(!attempt.commit());
    }
}
