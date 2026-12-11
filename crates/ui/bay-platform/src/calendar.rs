//! The system calendar (EventKit on macOS): access, calendars and their events.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::system::{
    CalendarAccess, calendar_access, calendar_changed, calendar_events, calendars,
    request_calendar_access,
};

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use unsupported::*;

/// No system calendar on Windows/Linux (capabilities::system_calendar): access reads as restricted, so the sidebar
/// and Settings show nothing to grant, and a request is refused.
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod unsupported {
    pub use bay_engine::host::CalendarAccess;

    pub fn calendar_access() -> CalendarAccess {
        CalendarAccess::Restricted
    }

    pub fn calendars() -> Vec<serde_json::Value> {
        Vec::new()
    }

    pub fn calendar_events(_start: f64, _end: f64, _ids: &[String]) -> String {
        "[]".to_owned()
    }

    pub fn calendar_changed() -> bool {
        false
    }

    pub fn request_calendar_access(done: impl FnOnce(bool) + 'static) {
        done(false);
    }
}
