//! Capture commands run while the browser is already borrowed. Layer actions borrow it on demand.

use crate::{
    app::{Inbound, Shell},
    host::ShellHost,
    platform::shell::PageView,
};
use bay_capture::{CaptureHost, CapturePages, Host, PageAction, Reply};
use gpui::{App, Entity};
use std::rc::Rc;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl CaptureHost for ShellHost {
    fn with_pages(&self, cx: &mut App, action: PageAction<'_>) {
        self.0.update(cx, |s, cx| action(s, cx));
    }
    fn library(&self) -> bay_library::Host {
        crate::library_host::host(&self.0)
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
