//! The JSON service bus: verbs asked by name ("area.method") with JSON in and out, and the events each area sends.
//!
//! On macOS the Swift services answer (bay_engine::macos::swift). A failed or unknown verb answers null, and callers
//! treat null as failure. Main thread only.

#[cfg(target_os = "macos")]
pub(crate) use bay_engine::macos::swift::{ask, call, subscribe};

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
pub(crate) mod routes;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
mod chromium;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::{ask, call, subscribe};

/// [`call`]'s answer as a future: null when it failed.
pub(crate) fn answer(
    name: &str,
    args: serde_json::Value,
) -> impl std::future::Future<Output = serde_json::Value> + 'static {
    let (sender, answer) = futures::channel::oneshot::channel();
    call(name, &args, move |value| {
        let _ = sender.send(value);
    });
    async move { answer.await.unwrap_or_default() }
}
