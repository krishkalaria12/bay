//! Page access and Site Controls for the translation UI.

use crate::{app::Shell, host::ShellHost};
use bay_translate::{Host, TranslateHost};
use gpui::{App, Entity};
use std::rc::Rc;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl TranslateHost for ShellHost {
    fn evaluate(&self, tab: &str, script: &str, cx: &App, done: Box<dyn FnOnce(Option<String>)>) {
        self.0.read(cx).evaluate_in(tab, script, done);
    }

    fn close_controls(&self, tab: &str, cx: &mut App) {
        crate::site::close(tab, cx);
    }

    fn downgrade(&self) -> Box<dyn Fn() -> Option<Host>> {
        let weak = self.0.downgrade();
        Box::new(move || weak.upgrade().as_ref().map(host))
    }
}
