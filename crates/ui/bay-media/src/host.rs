//! Engine events already run inside a browser update. Lend media just the fields it can
//! touch there, and let GPUI views enter the same scope through their host.

use std::rc::Rc;

use bay_host::AppHost;
use bay_platform::shell::{ChromeWindow, PageView};
use bay_runtime::Pages;
use bay_state::Browser;
use bay_theme::Theme;
use gpui::{AnyElement, App, Context};

use super::{Media, Reply};

pub struct Page<'a> {
    pub view: &'a PageView,
    pub document: (u64, u64),
}

pub struct MediaContext<'a> {
    pub store: &'a mut Browser,
    pub media: &'a mut Media,
    pub pages: &'a Pages,
    pub live: &'a dyn Fn(&str) -> Option<Page<'a>>,
    pub chrome: &'a dyn Fn(&str) -> Option<&'a ChromeWindow>,
    /// Only asynchronous requests need a sender. Keep it usable after this update ends.
    pub queue: &'a dyn Fn() -> Box<dyn Fn(Reply)>,
}

pub type Host = Rc<dyn MediaHost>;

pub trait MediaHost: AppHost {
    fn media<'a>(&self, cx: &'a App) -> &'a Media;
    /// Run once, notifying the browser if the action changed what it shows.
    fn with_media(&self, cx: &mut App, action: &mut dyn FnMut(&mut MediaContext) -> bool);
    fn tab_icon(&self, tab_id: &str, size: f32, theme: &Theme, cx: &mut App) -> AnyElement;
    fn toggle_site_controls(&self, tab_id: &str, cx: &mut App);
    /// A native menu may outlive its originating window.
    fn downgrade(&self) -> Box<dyn FnOnce() -> Option<Host>>;
}

impl dyn MediaHost {
    /// Rendering may populate caches without scheduling another render.
    pub(crate) fn cache<R>(&self, cx: &mut App, action: impl FnOnce(&mut MediaContext) -> R) -> R {
        let mut action = Some(action);
        let mut result = None;
        self.with_media(cx, &mut |media| {
            result = Some(action.take().expect("media host repeated an update")(media));
            false
        });
        result.expect("media host skipped an update")
    }

    pub(crate) fn change(&self, cx: &mut App, mut action: impl FnMut(&mut MediaContext)) {
        self.with_media(cx, &mut |media| {
            action(media);
            true
        });
    }
}

/// What the sidebar players and media overlays need of their containing view.
pub trait MediaWindow: Sized + 'static {
    fn media_host(&self) -> Host;
    fn window_id(&self) -> &str;
    fn dismiss_hover(&mut self, cx: &mut Context<Self>);
}
