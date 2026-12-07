//! Popup presentation leaves GPUI's mutable App borrow before entering a native menu loop.

use bay_widgets::MenuItem;
use gpui::{AnyWindowHandle, App, Window};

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
        let parent = Parent::Chromium(super::chromium::registered_window(origin));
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

/// For an owned continuation targeting an exact window, including a named browser window.
pub(crate) fn show_for_handle(
    origin: AnyWindowHandle,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(MenuResult, &mut App) + 'static,
) {
    match origin.update(cx, |_, window, _| Parent::capture(window)) {
        Ok(parent) => present(origin, parent, items, cx, done),
        Err(_) => {
            // The exact window may be on GPUI's update stack. Retry after it is restored;
            // native presentation is posted separately and cannot reenter App's borrow.
            cx.defer(move |cx| {
                let parent = origin
                    .update(cx, |_, window, _| Parent::capture(window))
                    .unwrap_or(Parent::Closed);
                present(origin, parent, items, cx, done);
            });
        }
    }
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
            let answer = if cx.windows().contains(&origin) {
                answer
            } else {
                Ok(None)
            };
            done(answer, cx);
        },
    );
}

enum Parent {
    Closed,
    #[cfg(target_os = "macos")]
    AppKit(bay_widgets::PopupParent),
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    Chromium(Option<bay_engine::chromium::shell::ChromeWindow>),
}

impl Parent {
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
        Self::Chromium(super::chromium::registered_window(window.window_handle()))
    }

    fn show(self, items: Vec<MenuItem>, done: Box<dyn FnOnce(MenuResult)>) {
        match self {
            // App completion is still asynchronous through answer's oneshot task.
            Self::Closed => done(Ok(None)),
            #[cfg(target_os = "macos")]
            Self::AppKit(parent) => parent.show(items, done),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            Self::Chromium(parent) => {
                let items = portable_items(items);
                let choice = items
                    .as_ref()
                    .ok()
                    .and_then(|items| bay_widgets::take_menu_choice(items));
                // This is a real native host task. cx.defer still runs inside App's borrow.
                bay_engine::chromium::defer(move || {
                    let items = match items {
                        Ok(items) => items,
                        Err(error) => return done(Err(error)),
                    };
                    let Some(parent) = parent.filter(|parent| parent.is_live()) else {
                        return done(Ok(None));
                    };
                    if let Some(choice) = choice {
                        return done(Ok(choice));
                    }
                    let request = serde_json::json!([items]);
                    bay_engine::chromium::services::call_parented(
                        Some(parent),
                        "BayShell",
                        "showMenu",
                        &request,
                        move |answer| {
                            done(match answer {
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

/// The app's Command shortcuts mean Control on these hosts. Reject ambiguous chords.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn portable_items(mut items: Vec<MenuItem>) -> Result<Vec<MenuItem>, String> {
    for item in &mut items {
        if item.modifiers.iter().any(|m| m == "command")
            && item.modifiers.iter().any(|m| m == "control")
        {
            return Err("menu shortcut combines Command and Control".into());
        }
        for modifier in &mut item.modifiers {
            match modifier.as_str() {
                "command" => *modifier = "control".into(),
                "option" => *modifier = "alt".into(),
                "function" => return Err("Function menu shortcuts are unsupported".into()),
                _ => {}
            }
        }
        if let Some(children) = item.children.take() {
            item.children = Some(portable_items(children)?);
        }
    }
    Ok(items)
}

#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn decode(value: serde_json::Value) -> MenuResult {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(id) => Ok(Some(id)),
        _ => Err("invalid popup menu reply".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_shortcuts_are_explicit_and_recursive() {
        let items = portable_items(vec![MenuItem::submenu(
            "More",
            vec![MenuItem::action("open", "Open").shortcut("o", &["command", "option"])],
        )])
        .unwrap();
        assert_eq!(
            items[0].children.as_ref().unwrap()[0].modifiers,
            ["control", "alt"]
        );
        assert!(
            portable_items(vec![
                MenuItem::action("open", "Open").shortcut("o", &["command", "control"])
            ])
            .is_err()
        );
        assert!(
            portable_items(vec![
                MenuItem::action("open", "Open").shortcut("o", &["function"])
            ])
            .is_err()
        );
    }

    #[test]
    fn replies_keep_dismissal_separate_from_invalid_protocol() {
        assert_eq!(decode(serde_json::Value::Null), Ok(None));
        assert_eq!(decode(serde_json::json!("open")), Ok(Some("open".into())));
        assert!(decode(serde_json::json!({"id":"open"})).is_err());
    }
}
