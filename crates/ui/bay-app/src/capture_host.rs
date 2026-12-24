//! Capture commands run while the browser is already borrowed. Layer actions borrow it on demand.

use crate::{
    app::{Inbound, Shell},
    host::ShellHost,
    platform::shell::PageView,
};
use bay_capture::{CaptureHost, CapturePages, Host, PageAction, PlacedOnEasel, Reply};
use bay_runtime::library::doc::{CaptureSource, LibraryMedia};
use gpui::{App, Entity};
use std::rc::Rc;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl CaptureHost for ShellHost {
    fn with_pages(&self, cx: &mut App, action: PageAction<'_>) {
        self.0.update(cx, |s, cx| action(s, cx));
    }
    fn place_on_easel(&self, window: &str, media: &str, cx: &mut App, done: PlacedOnEasel) {
        let library = crate::library_host::host(&self.0);
        crate::library::choose_easel_then(&library, window, media, cx, done);
    }
    fn forget_picture(&self, media: &LibraryMedia, cx: &mut App) {
        crate::library::forget_picture(media, cx);
    }
}

impl CapturePages for Shell {
    fn browser(&self) -> &bay_state::Browser {
        &self.store
    }
    fn page(&self, tab: &str) -> Option<&PageView> {
        self.live(tab).map(|p| p.page())
    }
    fn document_stamp(&self, tab: &str) -> Option<(u64, u64)> {
        self.live(tab).map(|p| p.document_stamp())
    }
    fn keep_picture(
        &self,
        path: &str,
        name: &str,
        source: Option<CaptureSource>,
        cx: &mut App,
    ) -> Option<LibraryMedia> {
        crate::library::keep_picture(&self.store, path, name, source, cx)
    }
    fn focus(&self, tab: &str) {
        self.tab_command(tab, "focus");
    }
    fn send_reply(&self) -> Box<dyn FnOnce(Reply)> {
        let queue = self.queue();
        Box::new(move |reply| {
            let _ = queue.unbounded_send(Inbound::Capture(reply));
        })
    }
}
