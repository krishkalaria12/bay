//! Web notifications' page side: a shown notification's click or close, reported back to its page.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::mac::notification_action;

/// The Chromium host routes notification clicks and closes to their page itself (notifications.cc); nothing goes
/// back through the app.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn notification_action(
    _page: &crate::platform::shell::PageView,
    _id: &str,
    action: &str,
) {
    eprintln!("bay: notification {action} delivery needs a native page notification adapter");
}
