//! Browser page access and toolbar contributions for desktop extensions.
use bay_extensions::{ExtensionsHost, ExtensionsWindow};
use bay_platform::LivePage;
use bay_theme::design::Roles;
use gpui::{AnyElement, App};

use crate::host::ShellHost;
use crate::window::BrowserWindow;

impl ExtensionsHost for ShellHost {
    fn page<'a>(&self, tab: &str, cx: &'a App) -> Option<LivePage<'a>> {
        let live = self.0.read(cx).live(tab)?;
        Some(LivePage {
            view: live.page(),
            document: live.document_stamp(),
        })
    }

    fn browser_id(&self, tab: &str, cx: &App) -> i64 {
        self.0.read(cx).page_facts(tab).browser_id
    }

    fn changed(&self, cx: &mut App) {
        self.0.update(cx, |shell, cx| shell.changed(cx));
    }

    fn manage_extensions(&self, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            shell.settings_request = Some(Some("extensions".to_owned()));
            shell.changed(cx);
        });
    }

    fn action_requests(&self, count: usize) {
        crate::diagnostics::add("extension_action_reads", count as u64);
    }

    fn plugin_count(&self) -> usize {
        bay_plugins_ui::toolbar::count()
    }

    fn plugin_buttons(&self, window: &str, r: &Roles) -> Vec<AnyElement> {
        bay_plugins_ui::toolbar::render(window, r)
    }
}

impl ExtensionsWindow for BrowserWindow {
    fn window_id(&self) -> &str {
        &self.id
    }

    fn has_cast(&self, cx: &App) -> bool {
        let host: bay_media::Host = self.host.clone();
        bay_media::has_cast(&host, &self.id, cx)
    }

    fn cast_button(&self, r: &Roles, cx: &App) -> Option<AnyElement> {
        let host: bay_media::Host = self.host.clone();
        bay_media::cast_button(&host, &self.id, r, cx)
    }
}
