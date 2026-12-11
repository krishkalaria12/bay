//! Host operations used by the shared app orchestration.
//!
//! Keep native handles, GPUI attachment and OS services in the selected adapter. There is no
//! fallback host: Windows/Linux must implement these operations before enabling the app there.
//!
//! `data_dir` selects documents through `DataDir::from_host`. A Chromium adapter must receive
//! `bay::DocumentStore::DefaultDirectory()` after Chromium's user-data path and `BAY_DATA_DIR`
//! handling, then supply that exact root with no further override. On macOS, `BAY_DATA_DIR` names
//! the document folder directly. Rust must not derive a new Windows/Linux profile path.

pub(crate) mod adoption;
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
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
pub(crate) mod menu_bar;
pub(crate) mod menus;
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
pub(crate) mod chromium;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use chromium::*;

/// Native page handoffs preserve private contexts; macOS retains its existing drag policy.
pub(crate) fn drop_tabs_outside(
    store: &mut bay_state::Browser,
    tabs: &[String],
    source: &str,
    x: f64,
    y: f64,
) -> Option<String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        bay_runtime::windows::drop_tabs_outside_with_private(store, tabs, source, x, y)
    }
    #[cfg(target_os = "macos")]
    {
        bay_runtime::windows::drop_tabs_outside(store, tabs, source, x, y)
    }
}

pub(crate) fn make_window(
    id: &str,
    profile: &str,
    private: bool,
    small: bool,
    handoff: &str,
    adopt: &str,
) -> Option<shell::ChromeWindow> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        shell::ChromeWindow::make_adopting(id, profile, private, small, handoff, adopt)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (handoff, adopt);
        shell::ChromeWindow::make(id, profile, private, small)
    }
}
pub(crate) fn release_page_offer(id: &str) {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        shell::release_offer(id);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = id;
    }
}

pub(crate) fn recover_failed_page_mount(page: &shell::PageView, recover: bool) {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        page.recover_failed_mount(recover);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (page, recover);
    }
}

/// Auxiliary windows share the hosted native backend without entering browser session state.
#[derive(Clone, Copy)]
pub(crate) enum AuxiliaryWindowKind {
    Settings,
    Import,
}

pub(crate) fn open_auxiliary_window<V: 'static + gpui::Render>(
    cx: &mut gpui::App,
    kind: AuxiliaryWindowKind,
    options: gpui::WindowOptions,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::Entity<V> + 'static,
) -> gpui::Task<gpui::Result<gpui::WindowHandle<V>>> {
    #[cfg(target_os = "macos")]
    {
        let _ = kind;
        cx.open_window(options, build)
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        gpui::Task::ready(chromium::open_auxiliary_window(cx, kind, options, build))
    }
}

/// Keep this subscription in the view so actual closure also cleans up forced removals.
pub(crate) fn on_auxiliary_window_closed(
    window: &gpui::Window,
    cx: &gpui::App,
    callback: impl FnOnce(&mut gpui::App) + 'static,
) -> gpui::Subscription {
    let id = window.window_handle().window_id();
    let mut callback = Some(callback);
    cx.on_window_closed(move |cx, closed| {
        if closed == id
            && let Some(callback) = callback.take()
        {
            callback(cx);
        }
    })
}
