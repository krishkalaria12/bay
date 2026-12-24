//! Lend the feature the browser's media state, live pages and inbound queue.

use std::rc::Rc;

use bay_host::AppHost;
use bay_media::{Host, Media, MediaContext, MediaHost, MediaWindow};
use bay_platform::LivePage;
use bay_theme::Theme;
use bay_theme::design::Ground;
use gpui::{AnyElement, App, Context, IntoElement, Styled, div, px};

use super::{Inbound, Shell};
use crate::host::ShellHost;
use crate::window::BrowserWindow;

impl Shell {
    pub(crate) fn with_media<R>(&mut self, run: impl FnOnce(&mut MediaContext) -> R) -> R {
        run(&mut MediaContext {
            store: &mut self.store,
            media: &mut self.media,
            pages: &self.pages,
            live: &|id| {
                self.live.get(id).map(|live| LivePage {
                    view: live.page(),
                    document: live.document_stamp(),
                })
            },
            chrome: &|id| self.open.get(id).map(|window| &window.chrome),
            queue: &|| {
                let queue = self.menu.sender();
                Box::new(move |reply| {
                    let _ = queue.unbounded_send(Inbound::Media(reply));
                })
            },
        })
    }
}

impl MediaWindow for BrowserWindow {
    fn media_host(&self) -> Host {
        self.host.clone()
    }

    fn window_id(&self) -> &str {
        &self.id
    }

    fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        self.dismiss_hover(cx);
    }
}

impl MediaHost for ShellHost {
    fn media<'a>(&self, cx: &'a App) -> &'a Media {
        &self.0.read(cx).media
    }

    fn with_media(&self, cx: &mut App, action: &mut dyn FnMut(&mut MediaContext) -> bool) {
        self.0.update(cx, |shell, cx| {
            if shell.with_media(action) {
                shell.changed(cx);
            }
        });
    }

    fn tab_icon(&self, tab_id: &str, size: f32, theme: &Theme, cx: &mut App) -> AnyElement {
        let store = &self.0.read(cx).store;
        let Some(tab) = store.tabs.get(tab_id) else {
            return div().size(px(size)).into_any_element();
        };
        let profile = store.engine_profile(&tab.space_id);
        let url = tab.url.clone();
        let icon = tab.favicon.clone();
        let image = self.profile_icon(&profile, &url, icon.as_deref(), cx);
        crate::command_bar::tab_icon(None, image, &url, size, &theme.roles(Ground::Panel))
    }

    fn toggle_site_controls(&self, tab_id: &str, cx: &mut App) {
        crate::site::toggle(
            &self.0,
            tab_id,
            bay_runtime::site::Popover::SiteControls,
            cx,
        );
    }

    fn downgrade(&self) -> Box<dyn FnOnce() -> Option<Host>> {
        let weak = self.0.downgrade();
        Box::new(move || Some(Rc::new(ShellHost(weak.upgrade()?))))
    }
}
