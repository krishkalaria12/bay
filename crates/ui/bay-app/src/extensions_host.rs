//! Browser page access and toolbar contributions for desktop extensions.
use bay_extensions::ExtensionsHost;
use bay_media::Page;
use bay_theme::Theme;
use gpui::{AnyElement, App};

use crate::host::ShellHost;

impl ExtensionsHost for ShellHost {
    fn page<'a>(&self, tab: &str, cx: &'a App) -> Option<Page<'a>> {
        let live = self.0.read(cx).live(tab)?;
        Some(Page {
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

    fn plugin_count(&self) -> usize {
        bay_plugins_ui::toolbar::count(&crate::plugins::Views)
    }

    fn plugin_buttons(&self, window: &str, theme: &Theme) -> Vec<AnyElement> {
        bay_plugins_ui::toolbar::render(&crate::plugins::Views, window, theme)
    }
}
