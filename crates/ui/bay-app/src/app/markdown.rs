//! Only native menu commands can create Easels or open files. The script has no write bridge.
mod editor;
pub(crate) use editor::{close_active_editor, edit_file, warn_before_quit};

use super::{Inbound, Live, Shell};
use futures::channel::mpsc::UnboundedSender;
use gpui::Context;
use std::path::PathBuf;

pub enum Event {
    Opened {
        token: u64,
        epoch: u64,
    },
    Export {
        token: u64,
        epoch: u64,
        window: String,
        source: Option<String>,
    },
    Saved(PathBuf),
}

impl Live {
    pub(super) fn has_markdown(&self) -> bool {
        self.markdown_epoch == Some(self.document.epoch())
    }

    pub(super) fn observe_document(&self, queue: UnboundedSender<Inbound>) {
        let token = self.token;
        let epoch = self.document.epoch();
        let script = format!(
            "{}\n{}\npost('result', JSON.stringify(bayMarkdown('Contents')));",
            bay_core::reading::ACTIVITY_OBSERVER,
            bay_core::reading::MARKDOWN_DOCUMENT,
        );
        self.page.evaluate(&script, move |answer| {
            if answer.as_deref() == Some("true") {
                let _ = queue.unbounded_send(Inbound::Markdown(Event::Opened { token, epoch }));
            }
        });
    }
}

impl Shell {
    pub(crate) fn export_markdown(&self, window: &str) {
        let Some(tab) = self.store.active_tab_id(window, None) else {
            return;
        };
        let Some(live) = self.live.get(&tab).filter(|live| live.has_markdown()) else {
            return;
        };
        if self.nonprivate_tab(&tab).is_none() {
            return;
        }
        let (token, epoch, window, queue) = (
            live.token,
            live.document.epoch(),
            window.to_owned(),
            self.queue(),
        );
        live.page.evaluate(
            "post('result', JSON.stringify(document[Symbol.for('bay.markdownDocument')] || null));",
            move |answer| {
                let source = answer.and_then(|text| serde_json::from_str::<String>(&text).ok());
                let _ = queue.unbounded_send(Inbound::Markdown(Event::Export {
                    token,
                    epoch,
                    window,
                    source,
                }));
            },
        );
    }

    pub(super) fn markdown_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Opened { token, epoch } => {
                if let Some(tab) = self.tokens.get(&token)
                    && let Some(live) = self.live.get_mut(tab)
                    && live.token == token
                    && live.document.epoch() == epoch
                {
                    live.markdown_epoch = Some(epoch);
                    self.tab_metric(tab, "markdown_opened");
                    self.changed(cx);
                }
            }
            Event::Saved(path) => {
                // Never reload an unrelated page after a tab navigates away from the edited file.
                for tab in self.store.tabs.values() {
                    if tab.url.starts_with("file:")
                        && url::Url::parse(&tab.url)
                            .ok()
                            .and_then(|u| u.to_file_path().ok())
                            .as_ref()
                            == Some(&path)
                    {
                        self.tab_command(&tab.id, "reload");
                    }
                }
            }
            Event::Export {
                token,
                epoch,
                window,
                source,
            } => {
                let Some(tab) = self.tokens.get(&token) else {
                    return;
                };
                if !self.live.get(tab).is_some_and(|live| {
                    live.token == token && live.document.epoch() == epoch && live.has_markdown()
                }) || self.store.active_tab_id(&window, None).as_ref() != Some(tab)
                    || self.nonprivate_tab(tab).is_none()
                    || !bay_runtime::library::lists::public_window(&self.store, &window)
                {
                    return;
                }
                let notes = source.map_or_else(Vec::new, |s| {
                    bay_runtime::markdown::easel_notes(|| self.store.new_id("item"), &s)
                });
                if notes.is_empty() {
                    crate::toast::show(
                        cx,
                        &window,
                        bay_host::Toast::plain("Couldn’t export this Markdown document."),
                    );
                    return;
                }
                let space = self.store.windows[&window].space_id.clone();
                let id = self.store.new_id("easel");
                let title = "Markdown";
                let now = self.store.now();
                if crate::library::change(cx, |data| {
                    data.create_easel(id.clone(), &space, title, now);
                    std::sync::Arc::make_mut(data.easels.get_mut(&id).unwrap()).items = notes;
                    true
                }) {
                    bay_runtime::library::actions::open_easel_tab(
                        &mut self.store,
                        &window,
                        &id,
                        title,
                    );
                    self.changed(cx);
                } else {
                    crate::toast::show(
                        cx,
                        &window,
                        bay_host::Toast::plain("Couldn’t create an Easel."),
                    );
                }
            }
        }
    }
}
