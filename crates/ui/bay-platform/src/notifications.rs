//! Web notifications' page side: a shown notification's click or close, reported back to its page.

#[cfg(target_os = "macos")]
pub use bay_engine::macos::mac::notification_action;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn notification_action(page: &crate::shell::PageView, id: &str, action: &str) {
    crate::page_host::send_page(page, "notificationAction", serde_json::json!([id, action]));
}
