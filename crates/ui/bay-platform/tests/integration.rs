//! The host adapters' code that runs without an engine, included by path: the library links the engine framework,
//! which loads only from inside the app bundle.

#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
#[path = "../src/caption.rs"]
mod caption;

#[allow(dead_code)]
#[path = "../src/capabilities.rs"]
mod capabilities;

#[allow(dead_code)]
#[path = "../src/services/routes.rs"]
pub mod routes;

#[cfg(feature = "chromium-host-tests")]
#[allow(dead_code)]
#[path = "../src/hosted.rs"]
pub mod hosted;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[allow(dead_code)]
mod services {
    pub(crate) use crate::routes;
}

#[path = "../src/menus/wire.rs"]
mod wire;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[path = "../src/net.rs"]
#[allow(dead_code, unused_imports)]
mod net;

mod integration {
    #[cfg(feature = "chromium-host-tests")]
    mod auxiliary_windows;
    mod hosted_pointer;
    mod service_routes;
}
