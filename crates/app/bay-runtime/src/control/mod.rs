//! Native local control plane for the `bay` command and external tools.
//!
//! Pure standard-library + serde implementation (no GPUI, no Tokio) so it sits cleanly in the
//! `app` layer (`bay-runtime`) and runs deterministically in unit tests. On macOS and Linux it
//! listens on an owner-only Unix domain socket (`BayControl.sock`); on Windows it binds an
//! ephemeral loopback TCP socket guarded by an owner-only token file.

pub mod caller;
pub mod peer;
pub mod pill;
pub mod protocol;
pub mod server;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use caller::{CallerInfo, CallerKind, sanitize_caller};
pub use peer::{
    ApprovalDecision, Doorbell, DoorbellStatus, PeerClass, PeerIdentity, StoredApproval,
};
pub use pill::{ControlPillState, PILL_LINGER_SECS, PillDisplay};
pub use protocol::{
    ControlError, MAX_JSON_DEPTH, MAX_LINE_BYTES, MIN_CLIENT_PROTOCOL, MethodSpec, PROTOCOL,
    Request, SOCKET_NAME, check_client_protocol, hello_payload, method_catalog,
    method_catalog_json, method_mutates, parse_request, reply_err, reply_ok, shows_control_pill,
};
pub use server::{
    ControlEvent, ControlReceiver, ControlReply, ControlSender, ControlServer, InboundRequest,
    channel as control_channel,
};

/// Path to the native control endpoint file inside Bay's data directory.
pub fn control_socket_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SOCKET_NAME)
}
