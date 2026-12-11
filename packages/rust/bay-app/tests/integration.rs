#[allow(dead_code)]
#[path = "../src/platform/capabilities.rs"]
pub mod capabilities;

#[allow(dead_code)]
#[path = "../src/platform/services/routes.rs"]
pub mod routes;

#[cfg(feature = "chromium-host-tests")]
#[allow(dead_code)]
#[path = "../src/platform/hosted.rs"]
pub mod hosted;

#[allow(dead_code)]
mod platform {
    #[cfg(feature = "chromium-host-tests")]
    pub(crate) use crate::hosted;
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    pub mod services {
        pub(crate) use crate::routes;
    }
}

#[path = "../src/platform/menus/wire.rs"]
mod wire;

#[path = "../src/sync/dispatch.rs"]
mod sync_dispatch;

#[path = "../src/live/connection.rs"]
mod live_connection;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[path = "../src/platform/net.rs"]
#[allow(dead_code, unused_imports)]
mod net;

mod integration {
    #[cfg(feature = "chromium-host-tests")]
    mod auxiliary_windows;
    mod hosted_pointer;
    mod service_routes;
    mod shared_folder_exports;
}
