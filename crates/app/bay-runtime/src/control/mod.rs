//! Native local control plane for the `bay` command and external tools.
//!
//! Pure standard-library + serde implementation (no GPUI, no Tokio) so it sits cleanly in the
//! `app` layer (`bay-runtime`) and runs deterministically in unit tests. On macOS and Linux it
//! listens on an owner-only Unix domain socket (`BayControl.sock`); on Windows it binds an
//! ephemeral loopback TCP socket guarded by an owner-only token file.

pub mod apply;
pub mod caller;
pub mod catalog;
pub mod code;
pub mod commands_policy;
pub mod driving;
pub mod events;
pub mod ops;
pub mod peer;
pub mod pill;
pub mod protocol;
pub mod server;
pub mod workspace;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use apply::{MAX_APPLY_OPS, execute_apply};
pub use caller::{CallerInfo, CallerKind, sanitize_caller};
pub use commands_policy::{CommandSpec, SAFE_COMMANDS, check_command, list_commands_json};
pub use driving::{Driving, Pointer};
pub use events::{
    ALL_EVENT_NAMES, EventBus, EventSubscription, LifecycleEvent, StoreEventTracker,
    event_matches_pattern, strip_url_query_fragment,
};
pub use ops::{ControlPostEffect, OpOutcome, dispatch_store_method};
pub use peer::{
    ApprovalDecision, Doorbell, DoorbellStatus, PeerClass, PeerIdentity, StoredApproval,
};
pub use pill::{ControlPillState, PILL_LINGER_SECS, PillDisplay};
pub use protocol::{
    ControlError, MAX_JSON_DEPTH, MAX_LINE_BYTES, MIN_CLIENT_PROTOCOL, MethodSpec, PROTOCOL,
    Request, SOCKET_NAME, check_client_protocol, find_method, hello_payload, method_catalog,
    method_catalog_filtered_json, method_catalog_json, method_mutates, parse_request, reply_err,
    reply_ok, shows_control_pill,
};
pub use server::{
    ControlEvent, ControlReceiver, ControlReply, ControlSender, ControlServer, InboundRequest,
    channel as control_channel,
};
pub use workspace::{
    PROTECTED_SETTINGS, TabRuntimeFacts, UsageSnapshot, is_private_space_id, is_public_tab,
    is_public_window, resolve_public_space, resolve_public_window,
};

/// The native socket or endpoint descriptor lives alongside Bay's session documents.
pub fn control_socket_path(documents: &Path) -> PathBuf {
    documents.join(SOCKET_NAME)
}

/// Chromium writes BayControl.json in DIR_USER_DATA. Its desktop host puts
/// documents in a child directory, while the Mac host nests Chromium instead.
pub fn devtools_control_file(documents: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(documents.join("Chromium/BayControl.json"))
    } else {
        Some(documents.parent()?.join("BayControl.json"))
    }
}
