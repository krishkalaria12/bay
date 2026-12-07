//! Popup presentation leaves GPUI's mutable App borrow before entering a native menu loop.

use bay_widgets::MenuItem;
use gpui::{AnyWindowHandle, App, Window};

mod wire;
use wire::result_for_origin;
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
use wire::{decode, portable_items};

pub(crate) type MenuResult = Result<Option<String>, String>;

/// An owned exact GPUI/native parent captured before releasing the interaction's borrows.
pub(crate) struct MenuParent {
    origin: AnyWindowHandle,
    parent: Parent,
}

impl MenuParent {
    /// Uses Shell's canonical browser mapping; never looks for an active or replacement window.
    pub(crate) fn for_browser(shell: &crate::app::Shell, id: &str) -> Option<Self> {
        let origin = shell.window_handle(id)?;
        #[cfg(target_os = "macos")]
        let parent = {
            let chrome = shell.chrome(id)?;
            // SAFETY: Shell owns this exact browser NSWindow during capture, on the main thread.
            let parent =
                unsafe { bay_widgets::PopupParent::from_window(chrome.ns_window().as_ptr()) }?;
            Parent::AppKit(parent)
        };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let parent = Parent::from_chromium_handle(origin);
        Some(Self { origin, parent })
    }

    pub(crate) fn show(
        self,
        items: Vec<MenuItem>,
        cx: &mut App,
        done: impl FnOnce(MenuResult, &mut App) + 'static,
    ) {
        present(self.origin, self.parent, items, cx, done);
    }
}

/// Captures the originating native window and pointer now. Completion reacquires App later.
// Direct Window consumers land in the adjacent migration commit.
#[allow(dead_code)]
pub(crate) fn show(
    window: &Window,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(MenuResult, &mut App) + 'static,
) {
    let origin = window.window_handle();
    let parent = Parent::capture(window);
    present(origin, parent, items, cx, done);
}

fn present(
    origin: AnyWindowHandle,
    parent: Parent,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(MenuResult, &mut App) + 'static,
) {
    super::answer(
        cx,
        |reply| parent.show(items, reply),
        move |answer, cx| {
            // A selection can already be queued when its originating GPUI window closes.
            let answer = result_for_origin(cx.windows().contains(&origin), answer);
            if let Err(error) = &answer {
                eprintln!("bay: popup menu failed: {error}");
            }
            done(answer, cx);
        },
    );
}

enum Parent {
    #[allow(dead_code)]
    Closed,
    #[cfg(target_os = "macos")]
    AppKit(bay_widgets::PopupParent),
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    #[cfg_attr(
        all(target_os = "macos", feature = "chromium-host-tests"),
        allow(dead_code)
    )]
    Chromium(Option<bay_engine::chromium::shell::ChromeWindow>, [f32; 2]),
}

impl Parent {
    #[allow(dead_code)]
    fn capture(window: &Window) -> Self {
        #[cfg(target_os = "macos")]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = HasWindowHandle::window_handle(window)
                && let RawWindowHandle::AppKit(handle) = handle.as_raw()
            {
                // SAFETY: GPUI owns the NSView during this call. Capture keeps a weak native window.
                if let Some(parent) =
                    unsafe { bay_widgets::PopupParent::from_view(handle.ns_view.as_ptr()) }
                {
                    return Self::AppKit(parent);
                }
            }
            Self::Closed
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        Self::from_chromium_handle(window.window_handle())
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
    fn from_chromium_handle(origin: AnyWindowHandle) -> Self {
        let parent = super::chromium::registered_window(origin);
        let anchor = parent
            .as_ref()
            .map(|window| {
                let state = window.state();
                [state.mouse_x, state.mouse_y]
            })
            .unwrap_or_default();
        Self::Chromium(parent, anchor)
    }

    fn show(self, items: Vec<MenuItem>, done: Box<dyn FnOnce(MenuResult)>) {
        match self {
            // App completion is still asynchronous through answer's oneshot task.
            Self::Closed => done(Ok(None)),
            #[cfg(target_os = "macos")]
            Self::AppKit(parent) => parent.show(items, done),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                feature = "chromium-host-tests"
            ))]
            Self::Chromium(parent, anchor) => {
                if bay_engine::chromium::host().is_none() {
                    return done(Err("host stopped".into()));
                }
                let done = wire::PendingReply::new(done);
                let items = portable_items(items);
                let choice = items
                    .as_ref()
                    .ok()
                    .and_then(|items| bay_widgets::take_menu_choice(items));
                // This is a real native host task. cx.defer still runs inside App's borrow.
                bay_engine::chromium::defer(move || {
                    let items = match items {
                        Ok(items) => items,
                        Err(error) => return done.finish(Err(error)),
                    };
                    let Some(parent) = parent.filter(|parent| parent.is_live()) else {
                        return done.finish(Ok(None));
                    };
                    if let Some(choice) = choice {
                        return done.finish(Ok(choice));
                    }
                    if !anchor.iter().all(|value| value.is_finite()) {
                        return done.finish(Err("invalid popup menu anchor".into()));
                    }
                    let request = serde_json::json!([items, anchor]);
                    bay_engine::chromium::services::call_parented(
                        Some(parent),
                        "BayShell",
                        "showMenu",
                        &request,
                        move |answer| {
                            done.finish(match answer {
                                Ok(value) => decode(value),
                                Err(error) if error == "parent window closed" => Ok(None),
                                Err(error) => Err(error),
                            });
                        },
                    );
                });
            }
        }
    }
}
