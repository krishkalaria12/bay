//! Popup presentation leaves GPUI's mutable App borrow before entering a native menu loop.

use bay_widgets::MenuItem;
use std::cell::Cell;

use gpui::{AnyWindowHandle, App, Pixels, Point, Window};

mod wire;
use wire::result_for_origin;
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests"
))]
use wire::{decode, portable_items};

pub type MenuResult = Result<Option<String>, String>;

thread_local! {
    /// Where the menus opened now go, when it isn't the pointer.
    static AT: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
}

/// Opens `menu` at a point in its window: for a key, which has nothing to do with the pointer. None keeps the pointer.
pub fn open_at<T>(at: Option<Point<Pixels>>, menu: impl FnOnce() -> T) -> T {
    AT.set(at);
    let opened = menu();
    AT.set(None);
    opened
}

/// An owned exact GPUI/native parent captured before releasing the interaction's borrows.
pub struct MenuParent {
    origin: AnyWindowHandle,
    parent: Parent,
}

impl MenuParent {
    /// A browser window's menu parent from the app's own mapping of it (its GPUI window and native window); never
    /// looks for an active or replacement window.
    pub fn for_browser(
        origin: AnyWindowHandle,
        chrome: Option<&crate::shell::ChromeWindow>,
    ) -> Option<Self> {
        #[cfg(target_os = "macos")]
        let parent = {
            let chrome = chrome?;
            // SAFETY: Shell owns this exact browser NSWindow during capture, on the main thread.
            let parent =
                unsafe { bay_widgets::PopupParent::from_window(chrome.ns_window().as_ptr()) }?;
            Parent::from_app_kit(parent)
        };
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        let parent = {
            let _ = chrome;
            Parent::from_chromium_handle(origin)
        };
        Some(Self { origin, parent })
    }

    /// The window that was clicked, captured now, for a menu that shows after async work or a first menu.
    pub fn capture(window: &Window) -> Self {
        Self {
            origin: window.window_handle(),
            parent: Parent::capture(window),
        }
    }

    /// Where its menu opens, in points from the window's top left: for what a choice opens there next.
    pub fn point(&self) -> Option<[f64; 2]> {
        match &self.parent {
            Parent::Closed => None,
            #[cfg(target_os = "macos")]
            Parent::AppKit(parent) => parent.point(),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                feature = "chromium-host-tests"
            ))]
            Parent::Chromium(_, at) => Some(at.map(f64::from)),
        }
    }

    pub fn show(
        self,
        items: Vec<MenuItem>,
        cx: &mut App,
        done: impl FnOnce(MenuResult, &mut App) + 'static,
    ) {
        present(self.origin, self.parent, items, cx, done);
    }
}

/// Captures the originating native window and pointer now. Completion reacquires App later.
pub fn show(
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
    let scale = cx.interface_scale();
    super::answer(
        cx,
        |reply| parent.show(items, scale, reply),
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
    #[cfg(target_os = "macos")]
    fn from_app_kit(parent: bay_widgets::PopupParent) -> Self {
        if let Some(at) = AT.get() {
            parent.place(at.x.into(), at.y.into());
        }
        Self::AppKit(parent)
    }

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
                    return Self::from_app_kit(parent);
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
        let anchor = match AT.get() {
            Some(at) => [at.x.into(), at.y.into()],
            None => parent
                .as_ref()
                .map(|window| {
                    let state = window.state();
                    [state.mouse_x, state.mouse_y]
                })
                .unwrap_or_default(),
        };
        Self::Chromium(parent, anchor)
    }

    fn show(self, items: Vec<MenuItem>, scale: f32, done: Box<dyn FnOnce(MenuResult)>) {
        match self {
            // App completion is still asynchronous through answer's oneshot task.
            Self::Closed => done(Ok(None)),
            #[cfg(target_os = "macos")]
            Self::AppKit(parent) => {
                parent.set_scale(scale);
                parent.show(items, done);
            }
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
                let choice = bay_widgets::take_menu_choice(&items);
                // This is a real native host task. cx.defer still runs inside App's borrow.
                bay_engine::chromium::defer(move || {
                    let Some(parent) = parent.filter(|parent| parent.is_live()) else {
                        return done.finish(Ok(None));
                    };
                    if let Some(choice) = choice {
                        return done.finish(Ok(choice));
                    }
                    if !anchor.iter().all(|value| value.is_finite()) {
                        return done.finish(Err("invalid popup menu anchor".into()));
                    }
                    // Preserve the original wire format at the default scale.
                    let request = if scale == 1. {
                        serde_json::json!([items, anchor])
                    } else {
                        serde_json::json!([items, anchor, scale])
                    };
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
