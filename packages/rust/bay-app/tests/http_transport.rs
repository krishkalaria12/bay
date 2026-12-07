//! HTTP adapter fixtures run without a native browser or external network.
//! On macOS, enable chromium-host-tests to compile the dormant host adapter.
#![cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]

#[path = "../src/platform/services/routes.rs"]
#[allow(dead_code)]
pub mod routes;
mod platform {
    pub mod services {
        pub(crate) use crate::routes;
    }
}
#[path = "../src/platform/net.rs"]
#[allow(dead_code, unused_imports)]
mod net;
