//! Toolbar.tsx ReloadButton and HistoryButton, including modified and middle clicks.

use bay_runtime::history::{history_items, parse_entries};
use bay_runtime::open::{OpenMode, open_mode_for, open_url};
use gpui::{Context, Modifiers};

use crate::app::{Inbound, Shell};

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
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.store.tabs.get(tab).filter(|t| !t.url.is_empty()) else {
            return;
        };
        let url = source.url.clone();
        self.store.activate(tab, Some(window));
        self.tab_command(tab, "focus");
        if self.store.live.get(tab).is_some_and(|l| l.is_loading) {
            self.tab_command(tab, "stop");
        } else if modifiers.platform {
            self.store.new_tab(
                window,
                bay_state::store::NewTab {
                    url: Some(url),
                    background: true,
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
        let available = self.history_state(tab);
        if !(if back { available.0 } else { available.1 }) {
            return;
        }
        self.store.activate(tab, Some(window));
        self.tab_command(tab, "focus");
        let mode = open_mode_for(modifiers.platform, modifiers.shift, modifiers.alt, middle);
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
pub fn hold_button(
    button: gpui::Stateful<gpui::Div>,
    shell: &gpui::Entity<Shell>,
    window: &str,
    tab: &str,
    back: bool,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    use gpui::prelude::*;
    let key = (window.to_owned(), tab.to_owned(), back);
    let moved = key.clone();
    let shell = shell.clone();
    button
        .on_mouse_down(gpui::MouseButton::Left, move |event, _, cx| {
            cx.stop_propagation();
            if !enabled {
                return;
            }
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
