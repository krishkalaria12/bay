//! Output of a single scratch turn. The CLI owns all simulated services.
use serde::{Deserialize, Serialize};

pub const MAX_SOURCE: usize = 1024 * 1024;
pub const MAX_REPLY: usize = 128 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Report {
    pub logs: Vec<String>,
    pub truncated: bool,
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub heap_bytes: i64,
}
