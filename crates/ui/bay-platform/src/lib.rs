//! Host operations used by the shared app orchestration.
//!
//! Keep native handles, GPUI attachment and OS services in the selected adapter. There is no
//! fallback host: Windows/Linux must implement these operations before enabling the app there.
//!
//! `data_dir` selects documents through `DataDir::from_host`. A Chromium adapter must receive
//! `bay::DocumentStore::DefaultDirectory()` after Chromium's user-data path and `BAY_DATA_DIR`
//! handling, then supply that exact root with no further override. On macOS, `BAY_DATA_DIR` names
//! the document folder directly. Rust must not derive a new Windows/Linux profile path.

use futures_core as _;
use futures_util as _;

// GPUI offers bindings for this action to the host before a focused native page.
// The app decides which chords are active in each window.
gpui::actions!(plugin_keys, [PluginHostKey]);

pub mod adoption;
pub mod hooks;
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
pub mod hosted;

// The window chrome every desktop draws: its accessibility settings, and the Windows/Linux caption buttons.
pub mod a11y;
pub mod caption;

// Native capabilities the app's features use, one module each. Each module re-exports the macOS engine's items
// unchanged on macOS; Windows/Linux implement the same items over the Chromium host's services.
pub mod about;
pub mod boosts;
pub mod calendar;
pub mod capabilities;
pub mod capture;
pub mod desktop;
pub mod diagnostics;
pub mod dialogs;
pub mod easel_live;
pub mod extensions;
pub mod files;
pub mod media;
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
pub mod menu_bar;
pub mod menus;
pub mod net;
pub mod notifications;
pub mod portal;
pub mod privacy;
pub mod prompts;
pub mod services;
pub mod site;
pub mod tidy;
pub mod webkit;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod page_host;

/// A tab's page while it's live, and which of its documents that is.
pub struct LivePage<'a> {
    pub view: &'a shell::PageView,
    pub document: (u64, u64),
}

/// Hands an answer a host operation may give later (`ask` gets the callback) to `then`, on the main thread with the
/// app. On macOS most operations answer during `ask`; `then` still runs on the next turn of the executor.
pub fn answer<T: 'static>(
    cx: &mut gpui::App,
    ask: impl FnOnce(Box<dyn FnOnce(T)>),
    then: impl FnOnce(T, &mut gpui::App) + 'static,
) {
    let (sender, answer) = futures_channel::oneshot::channel();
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
pub use macos::*;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code, unused_imports)
)]
pub mod chromium;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub use chromium::*;

/// Native page handoffs preserve private contexts; macOS retains its existing drag policy.
pub fn drop_tabs_outside(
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

pub fn make_window(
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
pub fn release_page_offer(id: &str) {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        shell::release_offer(id);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = id;
    }
}

/// Configure a plugin's standalone page before attaching its native view.
pub fn prepare_embedded_page(page: &shell::PageView) {
    #[cfg(target_os = "macos")]
    page.prepare_embed();
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    page.recover_failed_mount(true);
}

pub fn recover_failed_page_mount(page: &shell::PageView, recover: bool) {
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
pub enum AuxiliaryWindowKind {
    Document,
    Settings,
    Import,
}

pub fn open_auxiliary_window<V: 'static + gpui::Render>(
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
pub fn on_auxiliary_window_closed(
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

pub mod secret_queue;
/// Now, in milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Whether windows may take the keyboard and come forward: never in the test mode.
pub fn may_focus() -> bool {
    std::env::var_os("BAY_BACKGROUND").is_none()
}
