//! The system clock. The crates below this layer read none: the app gives them the time from here.

use std::time::{SystemTime, UNIX_EPOCH};

/// Now, in whole milliseconds since 1970, as `Date.now()`.
pub fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_millis() as f64)
}
