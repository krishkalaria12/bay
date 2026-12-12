//! The app's clock for its springs and curves (bay-runtime's motion).

use std::sync::OnceLock;
use std::time::Instant;

/// Seconds since the app's first frame of motion: the time bay-runtime's springs are read at.
pub fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
