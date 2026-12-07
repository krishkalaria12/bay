//! Web notifications' page side: a shown notification's click or close, reported back to its page.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::mac::notification_action;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn notification_action(page: &crate::platform::shell::PageView, id: &str, action: &str) {
    crate::platform::page_host::send_page(
        page,
        "notificationAction",
        serde_json::json!([id, action]),
    );
}
