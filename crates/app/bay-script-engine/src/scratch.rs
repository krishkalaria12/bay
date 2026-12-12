//! Output of a single scratch turn. The CLI owns all simulated services.
use serde::{Deserialize, Serialize};

pub const MAX_SOURCE: usize = 1024 * 1024;
pub const MAX_REPLY: usize = 128 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Report {
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub result: serde_json::Value,
    /// Generated, one-based line and column in the QuickJS module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<(u32, u32)>,
    pub logs: Vec<String>,
    pub truncated: bool,
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub heap_bytes: i64,
}
