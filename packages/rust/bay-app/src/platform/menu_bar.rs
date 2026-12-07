//! A Windows/Linux browser window's own menu bar: native Views controls the Chromium host draws above the
//! window's GPUI content (BayShell.setMenuBar). macOS keeps the one AppKit application menu instead.
//!
//! Each bar belongs to one exact window. Its choices come back as `BayShell.onMenuBarCommand` with the window
//! and the generation that built the bar; the app queues them and runs one only while that same bar, GPUI
//! window and native window are still current, in that window, never the focused or front one.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use bay_engine::chromium::{self as engine, shell::ChromeWindow};
use bay_widgets::{MenuItem, MenuState};
use futures::channel::mpsc::UnboundedSender;
use gpui::AnyWindowHandle;
use serde_json::{Value, json};

use crate::app::Inbound;

/// A command a native bar chose, as queued for the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MenuReply {
    pub window: String,
    pub generation: String,
    pub id: String,
}

impl MenuReply {
    fn decode(payload: &Value) -> Option<Self> {
        let text = |key: &str| {
            payload
                .get(key)?
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        Some(Self {
            window: text("window")?,
            generation: text("generation")?,
            id: text("id")?,
        })
    }
}

thread_local! {
    static NEXT_GENERATION: Cell<u64> = const { Cell::new(1) };
    /// Where chosen commands go; set by the first bar, once per app.
    static QUEUE: RefCell<Option<UnboundedSender<Inbound>>> = const { RefCell::new(None) };
}

fn listen(queue: &UnboundedSender<Inbound>) {
    let first = QUEUE.with_borrow_mut(|slot| slot.replace(queue.clone()).is_none());
    if !first {
        return;
    }
    engine::services::subscribe("BayShell", |event, payload| {
        if event != "onMenuBarCommand" {
            return;
        }
        let Some(reply) = MenuReply::decode(&payload) else {
            return;
        };
        QUEUE.with_borrow(|queue| {
            if let Some(queue) = queue {
                let _ = queue.unbounded_send(Inbound::BarMenu(reply));
            }
        });
    });
}

/// The native bar of one browser window, captured with the exact GPUI and native windows it draws in.
pub(crate) struct NativeBar {
    id: String,
    origin: AnyWindowHandle,
    chrome: ChromeWindow,
    /// The bar last sent; replies and updates for any other are stale.
    generation: RefCell<String>,
}

impl NativeBar {
    /// None until GPUI's window for `id` is registered with its live native window.
    pub(crate) fn capture(
        id: &str,
        origin: AnyWindowHandle,
        queue: &UnboundedSender<Inbound>,
    ) -> Option<Self> {
        let chrome = super::chromium::registered_window(origin).filter(|c| c.id() == id)?;
        listen(queue);
        Some(Self {
            id: id.to_owned(),
            origin,
            chrome,
            generation: RefCell::default(),
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// Still this window's bar: the same GPUI window, over a live native window.
    pub(crate) fn is_current(&self, origin: Option<AnyWindowHandle>) -> bool {
        origin == Some(self.origin) && self.chrome.is_live()
    }

    /// A queued choice runs only for the bar that offered it, in the window it was built for.
    pub(crate) fn accepts(&self, reply: &MenuReply, origin: Option<AnyWindowHandle>) -> bool {
        accepts(&self.id, &self.generation.borrow(), reply) && self.is_current(origin)
    }

    /// Replaces the bar. Earlier choices and updates no longer apply.
    pub(crate) fn set(&self, items: &[MenuItem]) {
        let generation = NEXT_GENERATION.with(|next| {
            let value = next.get();
            next.set(value + 1);
            format!("{}:{value}", self.id)
        });
        self.generation.replace(generation.clone());
        self.call("setMenuBar", json!([items, generation]));
    }

    pub(crate) fn update(&self, changed: &BTreeMap<String, MenuState>) {
        let generation = self.generation.borrow().clone();
        self.call("updateMenuBar", json!([changed, generation]));
    }

    /// Sends on a host task: the host lays the window out again, which reports back into the app.
    fn call(&self, method: &'static str, args: Value) {
        let chrome = self.chrome.clone();
        engine::defer(move || {
            engine::services::call_parented(
                Some(chrome),
                "BayShell",
                method,
                &args,
                move |answer| match answer {
                    Ok(Value::Bool(true)) => {}
                    Err(error) if error == "parent window closed" => {}
                    other => eprintln!("bay: {method} failed: {other:?}"),
                },
            );
        });
    }
}

impl Drop for NativeBar {
    fn drop(&mut self) {
        let generation = self.generation.take();
        if !generation.is_empty() {
            self.call("removeMenuBar", json!([generation]));
        }
    }
}

fn accepts(window: &str, generation: &str, reply: &MenuReply) -> bool {
    !generation.is_empty() && reply.window == window && reply.generation == generation
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(window: &str, generation: &str) -> MenuReply {
        MenuReply {
            window: window.into(),
            generation: generation.into(),
            id: "closeTab".into(),
        }
    }

    #[test]
    fn a_choice_runs_only_for_the_bar_and_window_that_offered_it() {
        assert!(accepts("w1", "w1:4", &reply("w1", "w1:4")));
        // W1's bar never acts for W2, even with W2 focused.
        assert!(!accepts("w2", "w2:5", &reply("w1", "w1:4")));
        // A bar rebuilt after the choice was queued drops it.
        assert!(!accepts("w1", "w1:6", &reply("w1", "w1:4")));
        // A removed bar accepts nothing.
        assert!(!accepts("w1", "", &reply("w1", "")));
    }

    #[test]
    fn replies_need_every_field() {
        let full = json!({ "window": "w1", "generation": "w1:2", "id": "newTab" });
        assert_eq!(
            MenuReply::decode(&full),
            Some(MenuReply {
                window: "w1".into(),
                generation: "w1:2".into(),
                id: "newTab".into(),
            })
        );
        for key in ["window", "generation", "id"] {
            let mut partial = full.clone();
            partial[key] = json!("");
            assert_eq!(MenuReply::decode(&partial), None, "{key}");
            partial.as_object_mut().unwrap().remove(key);
            assert_eq!(MenuReply::decode(&partial), None, "{key}");
        }
    }
}
