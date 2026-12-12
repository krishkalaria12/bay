//! Shared JavaScript execution primitives. No browser connection or CLI credentials.
pub mod host;
pub mod scratch;
pub mod transform;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

pub fn interrupt_handler(cancel: Arc<AtomicBool>, deadline: Option<Instant>) -> impl Fn() -> bool {
    move || cancel.load(Ordering::SeqCst) || deadline.is_some_and(|at| Instant::now() >= at)
}
