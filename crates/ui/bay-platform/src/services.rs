//! The JSON service bus: verbs asked by name ("area.method") with JSON in and out, and the events each area sends.
//!
//! On macOS the Swift services answer (bay_engine::macos::swift), but import, which runs in process. A failed or unknown verb answers null, and callers
//! treat null as failure. Main thread only.

/// The native parent captured when a UI request is created. Never resolves a window later.
#[derive(Clone)]
pub struct ServiceParent {
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    window: Option<bay_engine::chromium::shell::ChromeWindow>,
}

impl ServiceParent {
    /// Asks a UI service through the window that requested it.
    pub fn answer(
        self,
        name: &str,
        args: serde_json::Value,
    ) -> impl Future<Output = serde_json::Value> + 'static {
        let (sender, answer) = futures::channel::oneshot::channel();
        let done = move |value| {
            let _ = sender.send(value);
        };
        #[cfg(target_os = "macos")]
        call(name, &args, done);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        chromium::dispatch(Some(self), name, &args, done);
        async move { answer.await.unwrap_or_default() }
    }

    pub fn from_window(window: &gpui::Window) -> Self {
        Self::from_handle(Some(window.window_handle()))
    }

    fn from_handle(handle: Option<gpui::AnyWindowHandle>) -> Self {
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            feature = "chromium-host-tests"
        ))]
        {
            Self {
                window: handle.and_then(super::chromium::registered_window),
            }
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            feature = "chromium-host-tests"
        )))]
        {
            let _ = handle;
            Self {}
        }
    }

    /// A named request must match that registered native window. Unnamed requests capture
    /// GPUI's current active window once; absence is cancellation, with no fallback.
    pub fn capture(cx: &gpui::App, name: Option<&str>) -> Self {
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            feature = "chromium-host-tests"
        ))]
        if let Some(name) = name {
            let hooks = crate::hooks::hooks();
            if name == hooks.settings_name {
                // Settings has a unique native ID per lifetime. Resolve its logical name
                // by the existing typed GPUI window, without borrowing the view or Shell.
                let mut settings = cx
                    .windows()
                    .into_iter()
                    .filter(|handle| (hooks.is_settings_window)(*handle));
                let handle = settings.next().filter(|_| settings.next().is_none());
                return Self::from_handle(handle);
            }
            return Self {
                window: cx.windows().into_iter().find_map(|handle| {
                    super::chromium::registered_window(handle).filter(|window| window.id() == name)
                }),
            };
        }
        let _ = name;
        Self::from_handle(cx.active_window())
    }

    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    pub fn call(
        self,
        module: &str,
        method: &str,
        args: &serde_json::Value,
        done: impl FnOnce(Result<serde_json::Value, String>) + 'static,
    ) {
        if self.window.is_none() && bay_engine::chromium::services::requires_window(module, method)
        {
            (crate::hooks::hooks().picker_without_window)();
        }
        bay_engine::chromium::services::call_parented(self.window, module, method, args, done);
    }
}

#[cfg(target_os = "macos")]
pub use bay_engine::macos::swift::subscribe;

/// Import runs in process (import::native); Swift answers the rest, Dia's tabs among them.
#[cfg(target_os = "macos")]
pub fn call(name: &str, args: &serde_json::Value, done: impl FnOnce(serde_json::Value) + 'static) {
    let hooks = crate::hooks::hooks();
    if (hooks.handles)(name) {
        (hooks.call)(name, args, Box::new(done))
    } else {
        bay_engine::macos::swift::call(name, args, done)
    }
}

#[cfg(target_os = "macos")]
pub fn ask(name: &str, args: &serde_json::Value) -> serde_json::Value {
    let hooks = crate::hooks::hooks();
    if (hooks.handles)(name) {
        (hooks.ask)(name, args)
    } else {
        bay_engine::macos::swift::ask(name, args)
    }
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
#[cfg_attr(
    all(target_os = "macos", feature = "chromium-host-tests"),
    allow(dead_code)
)]
pub mod routes;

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
pub use chromium::{ask, call, subscribe};

/// [`call`]'s answer as a future: null when it failed.
pub fn answer(
    name: &str,
    args: serde_json::Value,
) -> impl std::future::Future<Output = serde_json::Value> + 'static {
    let (sender, answer) = futures::channel::oneshot::channel();
    call(name, &args, move |value| {
        let _ = sender.send(value);
    });
    async move { answer.await.unwrap_or_default() }
}
