//! Portable telemetry. Callers supply time, random bytes, folders and network results.
pub mod archive;
pub mod consent;
pub mod crash;
pub mod daily;
pub mod disclosure;
pub mod feedback;
pub mod ids;
pub mod local;
pub mod perf;
mod queue;
pub mod sanitize;
pub use consent::{Consent, PeriodTally, Saved};
pub use queue::{Client, Delivery, PostStats, cli, otlp_attributes};

pub const STATE_DOC: &str = "telemetry.json";
pub const QUEUE_DOC: &str = "telemetry-queue.json";
pub const DAILY_DOC: &str = "telemetry-daily.json";
pub const MAX_EVENTS: usize = 1000;
pub const MAX_LOGS: usize = 200;
pub const MAX_DOC: usize = 16 * 1024 * 1024;
pub const SHARING_TITLE: &str = "Share anonymous crash reports and usage stats";
pub const SHARING_SUMMARY: &str = "Share crashes, errors, feature counts and speed. Even when off, Bay keeps a local copy of diagnostics for up to seven days.";
pub const DAILY_TITLE: &str = "Count me once a day";
pub const DAILY_SUMMARY: &str = "Once a day, Bay sends its version, channel, system and processor type, with no ID for you or this computer.";

pub mod keys {
    pub const DESKTOP: &str = "bay-desktop-v1";
    pub const CLI: &str = "bay-cli-v1";
    pub const IOS: &str = "bay-ios-v1";
    pub const ANDROID: &str = "bay-android-v1";
    pub const SITE: &str = "bay-site-v1";
}

/// Overrides cannot redirect an installed release. Debug copies dry-run unless isolated.
pub fn collector(debug: bool, isolated: bool, endpoint: Option<&str>) -> Option<String> {
    if !isolated {
        return (!debug).then(|| "https://baybrowser.in/otel/v1/logs".to_owned());
    }
    let parsed = url::Url::parse(endpoint?).ok()?;
    (matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        && matches!(parsed.scheme(), "http" | "https")
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none())
    .then(|| parsed.to_string())
}
