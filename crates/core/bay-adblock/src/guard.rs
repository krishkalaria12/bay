//! Keeps a panic from reaching the C++ that called: one that leaves an `extern "C"` function ends the browser.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};

static CAUGHT: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// Makes this thread's next guarded call panic.
    pub(crate) static PANIC_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `run` answers, or `fallback` when it panics (in a build where panics unwind). What outlives a call sits behind
/// locks that keep working after a panic, so the next call may use it.
pub fn guard<T>(fallback: T, run: impl FnOnce() -> T) -> T {
    let run = AssertUnwindSafe(|| {
        #[cfg(test)]
        assert!(!PANIC_NEXT.take(), "a test's panic");
        run()
    });
    catch_unwind(run).unwrap_or_else(|_| {
        CAUGHT.fetch_add(1, Ordering::Relaxed);
        fallback
    })
}

/// How many panics [`guard`] caught in this process since the last call.
pub fn take_caught() -> u64 {
    CAUGHT.swap(0, Ordering::Relaxed)
}
