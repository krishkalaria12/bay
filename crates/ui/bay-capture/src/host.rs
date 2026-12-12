//! Page access while dispatching a command, and the handle a capture layer keeps between frames.

use super::Reply;
use bay_host::AppHost;
use bay_platform::shell::PageView;
use bay_state::Browser;
use gpui::App;
use std::rc::Rc;

/// Borrowed while the app dispatches an engine message or a browser command.
/// The dispatch already holds the browser entity, so it cannot borrow it again via AppHost.
pub trait CapturePages {
    fn browser(&self) -> &Browser;
    fn page(&self, tab: &str) -> Option<&PageView>;
    fn document_stamp(&self, tab: &str) -> Option<(u64, u64)>;
    fn focus(&self, tab: &str);
    fn send_reply(&self) -> Box<dyn FnOnce(Reply)>;
}

impl dyn CapturePages + '_ {
    pub(crate) fn evaluate(
        &self,
        tab: &str,
        script: &str,
        done: impl FnOnce(Option<String>) + 'static,
    ) {
        match self.page(tab) {
            Some(page) => page.evaluate(script, done),
            None => done(None),
        }
    }
}

pub type Host = Rc<dyn CaptureHost>;
pub type PageAction<'a> = Box<dyn FnOnce(&dyn CapturePages, &mut App) + 'a>;

pub trait CaptureHost: AppHost {
    fn with_pages(&self, cx: &mut App, action: PageAction<'_>);
    fn library(&self) -> bay_library::Host;
}

impl dyn CaptureHost {
    pub(crate) fn update(&self, cx: &mut App, action: impl FnOnce(&dyn CapturePages, &mut App)) {
        self.with_pages(cx, Box::new(action));
    }
}
