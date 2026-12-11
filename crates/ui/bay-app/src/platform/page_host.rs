//! Shared by the Windows/Linux capability adapters: host calls whose answer only matters when it fails, and the
//! page-scoped operations that wait for the hosted page's lease.

use bay_engine::chromium::services as host;
use serde_json::Value;

/// Asks the host, logging a failure: for operations whose callers expect no answer.
pub(crate) fn send(module: &'static str, method: &'static str, args: Value) {
    host::call(module, method, &args, move |answer| {
        if let Err(error) = answer {
            eprintln!("bay: {module}.{method} failed: {error}");
        }
    });
}

/// A page operation the Windows/Linux host has no per-page service for yet (it needs the hosted page's lease,
/// SERVICES.md): logged, so a missing backend never looks like success.
pub(crate) fn page_unsupported(operation: &str) {
    eprintln!("bay: {operation} needs a per-page host service on this desktop");
}

/// Sends a command through the page's lease, including after deferred attachment.
pub(crate) fn send_page(
    page: &crate::platform::shell::PageView,
    command: &'static str,
    params: Value,
) {
    page.call(command, &params, move |answer| {
        if let Err(error) = answer {
            eprintln!("bay: page {command} failed: {error}");
        }
    });
}
