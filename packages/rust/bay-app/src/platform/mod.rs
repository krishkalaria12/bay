//! Host operations used by the shared app orchestration.
//!
//! Keep native handles, GPUI attachment and OS services in the selected adapter. There is no
//! fallback host: Windows/Linux must implement these operations before enabling the app there.
//!
//! `data_dir` selects documents through `DataDir::from_host`. A Chromium adapter must receive
//! `bay::DocumentStore::DefaultDirectory()` after Chromium's user-data path and `BAY_DATA_DIR`
//! handling, then supply that exact root with no further override. On macOS, `BAY_DATA_DIR` names
//! the document folder directly. Rust must not derive a new Windows/Linux profile path.

pub mod hosted;

pub(crate) use crate::desktop as integration;

// Native capabilities the app's features use, one module each. Each module re-exports the macOS engine's items
// unchanged on macOS; Windows/Linux implement the same items over the Chromium host's services.
pub(crate) mod about;
pub(crate) mod boosts;
pub(crate) mod calendar;
pub mod capabilities;
pub(crate) mod capture;
pub(crate) mod desktop;
pub(crate) mod dialogs;
pub(crate) mod easel_live;
pub(crate) mod extensions;
pub(crate) mod files;
pub(crate) mod media;
pub(crate) mod net;
pub(crate) mod notifications;
pub(crate) mod privacy;
pub(crate) mod prompts;
pub(crate) mod services;
pub(crate) mod site;
pub(crate) mod webkit;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod page_host;

/// Hands an answer a host operation may give later (`ask` gets the callback) to `then`, on the main thread with the
/// app. On macOS most operations answer during `ask`; `then` still runs on the next turn of the executor.
pub(crate) fn answer<T: 'static>(
    cx: &mut gpui::App,
    ask: impl FnOnce(Box<dyn FnOnce(T)>),
    then: impl FnOnce(T, &mut gpui::App) + 'static,
) {
    let (sender, answer) = futures::channel::oneshot::channel();
    ask(Box::new(move |value| {
        let _ = sender.send(value);
    }));
    cx.spawn(async move |cx| {
        if let Ok(value) = answer.await {
            cx.update(|cx| then(value, cx));
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code, unused_imports)
)]
mod chromium;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;
