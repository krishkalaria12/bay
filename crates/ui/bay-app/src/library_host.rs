//! Desktop operations used by the Library, Easels, Boosts and shared folders.

use std::rc::Rc;

use bay_library::{BoostPages, Host, LibraryHost};
use bay_state::Browser;
use gpui::{App, Entity};

use crate::app::Shell;
use crate::host::ShellHost;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl LibraryHost for ShellHost {
    fn boost_pages<'a>(&self, cx: &'a App) -> &'a dyn BoostPages {
        self.0.read(cx)
    }
    fn pages(&self) -> bay_parts::page::Host {
        crate::pages_host::host(&self.0)
    }

    fn weak_library(&self) -> Box<dyn FnOnce() -> Option<Host>> {
        let weak = self.0.downgrade();
        Box::new(move || weak.upgrade().map(|shell| host(&shell)))
    }

    fn close_site(&self, tab: &str, cx: &mut App) {
        crate::site::close(tab, cx);
    }

    fn close_tab(&self, tab: &str, cx: &mut App) {
        self.0.update(cx, |shell, cx| shell.close_tab(tab, cx));
    }

    fn new_space(&self, window: &str, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            shell.edit_space = Some((window.to_owned(), String::new(), false));
            cx.notify();
        });
    }

    fn space_menu(&self, window: &str, space: &str, cx: &mut App) {
        crate::sidebar::menus::space_menu(&self.0, window, space, cx);
    }

    fn copy_image(&self, path: &str, done: Box<dyn FnOnce(bool)>) {
        crate::capture::copy_to_clipboard(path, None, done);
    }

    fn shared_folders_off(&self) -> bool {
        crate::kill_switches::off("sharedFolders")
    }

    fn inspect(&self, window: &str, cx: &App) {
        self.0.read(cx).page_dev_tools(window, Some("inspect"));
    }

    fn open_library(&self, window: Option<&str>, section: Option<&str>, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            if let Some(w) = shell.store.resolve_window_id(window) {
                crate::library::open_library_in(&mut shell.store, &w, section, cx);
            }
            shell.changed(cx);
        });
    }
}

impl BoostPages for Shell {
    fn browser(&self) -> &Browser {
        &self.store
    }

    fn shown_tabs(&self, window: &str) -> Vec<String> {
        self.shown_tabs(window)
    }

    fn page_token(&self, tab: &str) -> Option<u64> {
        self.live(tab).map(|live| live.token())
    }

    fn apply_style(&self, tab: &str, style: &str) {
        if let Some(live) = self.live(tab) {
            bay_platform::boosts::set_boost_style(live.page(), style);
        }
    }

    fn record_element_edit(&self, layout: bool) {
        let action = if layout {
            "element_layout"
        } else {
            "element_hidden"
        };
        crate::telemetry::record("browser_action", serde_json::json!({"action":action}));
    }

    fn evaluate_picker(&self, tab: &str, script: &str) {
        self.evaluate_in(tab, script, |_| {});
    }
}
