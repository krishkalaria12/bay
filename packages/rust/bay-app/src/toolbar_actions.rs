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
