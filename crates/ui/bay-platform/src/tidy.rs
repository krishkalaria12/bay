//! The on-device model the Tidy features use (Apple Intelligence on the Mac).

use bay_runtime::tidy_tabs::ModelStatus;

/// Where the Mac's model stands now: Apple Intelligence can be turned on, or finish downloading, while Bay runs.
pub fn model_status() -> ModelStatus {
    if !crate::capabilities::CURRENT.on_device_model {
        return ModelStatus::Unavailable;
    }
    ModelStatus::parse(&crate::services::ask(
        crate::services::Verb::TidyTabsStatus,
        &serde_json::json!({}),
    ))
}
