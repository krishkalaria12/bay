//! Back, Forward and Reload, in a page's toolbar and in the sidebar's header, with modified and middle clicks.

use bay_runtime::history::{history_items, parse_entries};
use bay_runtime::open::{OpenMode, open_mode_for, open_url};
use bay_theme::design::Roles;
use bay_widgets::ui::IconButton;
use gpui::{AnyElement, Context, Modifiers, MouseButton, SharedString, div, prelude::*};

use crate::app::{Inbound, Shell};

/// GPUI keeps the Windows logo key separate from Control. Ctrl+Alt may be AltGr.
pub(crate) fn primary_modifier(keys: Modifiers) -> bool {
    bay_runtime::desktop_shortcuts::primary_modifier(
        cfg!(target_os = "macos"),
        keys.platform,
        keys.control,
        keys.alt,
    )
}

fn alt_graph(keys: Modifiers) -> bool {
    !cfg!(target_os = "macos") && keys.control && keys.alt
}

pub struct HistoryReply {
    tab: String,
    back: bool,
    window: String,
    mode: OpenMode,
    entries: Option<String>,
}

impl Shell {
    pub fn toolbar_reload(
        &mut self,
        tab: &str,
        window: &str,
        modifiers: Modifiers,
        middle: bool,
        cx: &mut Context<Self>,
    ) {
        if alt_graph(modifiers) {
            return;
        }
        let Some(source) = self.store.tabs.get(tab).filter(|t| !t.url.is_empty()) else {
            return;
        };
        let url = source.url.clone();
        self.store.activate(tab, Some(window));
        self.tab_command(tab, "focus");
        if self.store.live.get(tab).is_some_and(|l| l.is_loading) {
            self.tab_command(tab, "stop");
        } else if middle || primary_modifier(modifiers) {
            self.store.new_tab(
                window,
                bay_state::store::NewTab {
                    url: Some(url),
                    background: !modifiers.shift,
                    opener_id: Some(tab.to_owned()),
                    ..Default::default()
                },
            );
        } else {
            self.tab_command(
                tab,
                if modifiers.shift {
                    "reloadIgnoringCache"
                } else {
                    "reload"
                },
            );
        }
        self.changed(cx);
    }

    pub fn toolbar_history(
        &mut self,
        tab: &str,
        back: bool,
        window: &str,
        modifiers: Modifiers,
        middle: bool,
        cx: &mut Context<Self>,
    ) {
        if alt_graph(modifiers) {
            return;
        }
        let available = self.history_state(tab);
        if !(if back { available.0 } else { available.1 }) {
            return;
        }
        self.store.activate(tab, Some(window));
        self.tab_command(tab, "focus");
        let mode = open_mode_for(
            primary_modifier(modifiers),
            modifiers.shift,
            modifiers.alt,
            middle,
        );
        if matches!(mode, OpenMode::Current | OpenMode::Split) {
            self.go(tab, back);
        } else if let Some(page) = self.live(tab) {
            let (queue, tab, window) = (self.queue(), tab.to_owned(), window.to_owned());
            page.page().history(move |entries| {
                let _ = queue.unbounded_send(Inbound::ToolbarHistory(HistoryReply {
                    tab,
                    back,
                    window,
                    mode,
                    entries,
                }));
            });
        } else {
            self.toolbar_history_read(HistoryReply {
                tab: tab.to_owned(),
                back,
                window: window.to_owned(),
                mode,
                entries: None,
            });
        }
        self.changed(cx);
    }

    pub fn toolbar_history_read(&mut self, reply: HistoryReply) {
        let Some(tab) = self.store.tabs.get(&reply.tab) else {
            return;
        };
        let entries = parse_entries(reply.entries.as_deref());
        let kept = tab
            .new_tab_history
            .as_ref()
            .map(|k| (k.url.as_str(), k.title.as_str()));
        let items = history_items(
            &entries,
            reply.back,
            kept,
            self.page_facts(&reply.tab).back_to_new_tab,
            1,
        );
        if let Some(item) = items.first().filter(|item| !item.url.is_empty()) {
            open_url(&mut self.store, &item.url, Some(&reply.window), reply.mode);
        }
    }
}

/// Where Back, Forward and Reload stand: a page's toolbar or the sidebar's header, which their ids begin with.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub bar: &'static str,
    pub shell: &'a gpui::Entity<Shell>,
    pub window: &'a str,
    pub tab: Option<&'a str>,
}

impl Place<'_> {
    fn id(&self, name: &str) -> SharedString {
        format!("{}-{name}", self.bar).into()
    }
}

/// Back or Forward: a click goes; held or right-clicked, it lists the history; a middle click opens it in a new tab.
pub fn history_button(place: Place, r: &Roles, back: bool, enabled: bool) -> AnyElement {
    let (id, hold, symbol, name) = if back {
        let name = bay_runtime::desktop_text::shortcut(
            "pageMenu.back",
            bay_widgets::tokens::hint("⌘[", "Alt+Left"),
        );
        ("back", "back-hold", "chevron.left", name)
    } else {
        let name = bay_runtime::desktop_text::shortcut(
            "pageMenu.forward",
            bay_widgets::tokens::hint("⌘]", "Alt+Right"),
        );
        ("forward", "forward-hold", "chevron.right", name)
    };
    let button = IconButton::new(place.id(id), symbol, name, r);
    let Some(tab) = place.tab.filter(|_| enabled) else {
        return button.disabled(true).into_any_element();
    };
    let click = (place.shell.clone(), place.window.to_owned(), tab.to_owned());
    let (menu, middle) = (click.clone(), click.clone());
    let button = button.on_click(move |event, _, cx| {
        cx.stop_propagation();
        let (shell, window, tab) = &click;
        if held(window, tab, back, cx) {
            return;
        }
        shell.update(cx, |shell, cx| {
            shell.toolbar_history(tab, back, window, event.modifiers(), false, cx)
        });
    });
    let frame = div().id(place.id(hold));
    hold_button(frame, place.shell, place.window, tab, back)
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            let (shell, window, tab) = &menu;
            shell.read(cx).history_menu(window, tab, back);
        })
        .on_mouse_down(MouseButton::Middle, move |event, _, cx| {
            cx.stop_propagation();
            let (shell, window, tab) = &middle;
            shell.update(cx, |shell, cx| {
                shell.toolbar_history(tab, back, window, event.modifiers, true, cx)
            });
        })
        .child(button)
        .into_any_element()
}

/// Reload, or Stop while the page loads.
pub fn reload_button(place: Place, r: &Roles, has_page: bool, loading: bool) -> AnyElement {
    let (symbol, name) = if loading {
        (
            "xmark",
            bay_runtime::desktop_text::label("pageMenu.stop").to_owned(),
        )
    } else {
        let name = bay_runtime::desktop_text::shortcut(
            "pageMenu.reload",
            bay_widgets::tokens::hint("⌘R", "Ctrl+R"),
        );
        ("arrow.clockwise", name)
    };
    let (shell, window) = (place.shell.clone(), place.window.to_owned());
    let tab = place.tab.map(str::to_owned);
    let middle = (shell.clone(), window.clone(), tab.clone());
    let button = IconButton::new(place.id("reload"), symbol, name, r)
        .disabled(!has_page)
        .on_click(move |event, _, cx| {
            cx.stop_propagation();
            if let Some(tab) = &tab {
                shell.update(cx, |shell, cx| {
                    shell.toolbar_reload(tab, &window, event.modifiers(), false, cx)
                });
            }
        });
    div()
        .flex_none()
        .child(button)
        .on_mouse_down(MouseButton::Middle, move |event, _, cx| {
            cx.stop_propagation();
            let (shell, window, tab) = &middle;
            if let Some(tab) = tab {
                shell.update(cx, |shell, cx| {
                    shell.toolbar_reload(tab, window, event.modifiers, true, cx);
                });
            }
        })
        .into_any_element()
}

#[derive(Default)]
struct Holds {
    ticket: u64,
    buttons:
        std::collections::HashMap<(String, String, bool), (u64, bay_runtime::toolbar_hold::Hold)>,
}
impl gpui::Global for Holds {}
pub fn held(window: &str, tab: &str, back: bool, cx: &mut gpui::App) -> bool {
    cx.default_global::<Holds>()
        .buttons
        .remove(&(window.to_owned(), tab.to_owned(), back))
        .is_some_and(|(_, h)| h.fired())
}
pub fn release_holds(window: &str, cx: &mut gpui::App) {
    for ((w, _, _), (_, h)) in &mut cx.default_global::<Holds>().buttons {
        if w == window {
            h.release();
        }
    }
}
/// Makes `button` list the history while it's held.
fn hold_button(
    button: gpui::Stateful<gpui::Div>,
    shell: &gpui::Entity<Shell>,
    window: &str,
    tab: &str,
    back: bool,
) -> gpui::Stateful<gpui::Div> {
    let key = (window.to_owned(), tab.to_owned(), back);
    let moved = key.clone();
    let shell = shell.clone();
    button
        .on_mouse_down(gpui::MouseButton::Left, move |event, _, cx| {
            cx.stop_propagation();
            let state = cx.default_global::<Holds>();
            state.ticket += 1;
            let ticket = state.ticket;
            let hold = bay_runtime::toolbar_hold::Hold::new(
                f64::from(f32::from(event.position.x)),
                f64::from(f32::from(event.position.y)),
                crate::motion::now(),
            );
            state.buttons.insert(key.clone(), (ticket, hold));
            let (key, shell) = (key.clone(), shell.clone());
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(450))
                    .await;
                cx.update(|cx| {
                    let fire = cx
                        .default_global::<Holds>()
                        .buttons
                        .get_mut(&key)
                        .is_some_and(|(current, hold)| {
                            *current == ticket && hold.fire(crate::motion::now())
                        });
                    if fire {
                        crate::sidebar::dev::record(|| {
                            serde_json::json!({
                                "kind":"historyLongPress", "window":key.0, "tab":key.1,
                                "back":key.2, "at":crate::motion::now()
                            })
                        });
                        if std::env::var("BAY_BACKGROUND").as_deref() != Ok("1") {
                            shell.read(cx).history_menu(&key.0, &key.1, key.2);
                        }
                    }
                });
            })
            .detach();
        })
        .on_mouse_move(move |event, _, cx| {
            if let Some((_, hold)) = cx.default_global::<Holds>().buttons.get_mut(&moved) {
                hold.travel(
                    f64::from(f32::from(event.position.x)),
                    f64::from(f32::from(event.position.y)),
                );
            }
        })
}
