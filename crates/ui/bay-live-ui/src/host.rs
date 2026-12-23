//! App integrations that belong to the sidebar, Settings and installed plugins.

use std::rc::Rc;

use bay_host::AppHost;
use bay_live::{FolderKind, LiveError, LiveItem};
use futures::future::LocalBoxFuture;
use gpui::{App, AsyncApp, Context};

pub type Host = Rc<dyn LiveHost>;

pub trait LiveHost: AppHost {
    fn downgrade(&self) -> Box<dyn FnOnce() -> Option<Host>>;
    fn feed_subscribed(&self);
    fn revision(&self, cx: &App) -> u64;
    fn rename(&self, window: String, key: String, cx: &mut App);
    fn open_icon_picker(&self, window: &str, folder: &str, cx: &mut App);
    fn choose_icon(&self, window: &str, icon: &str, cx: &mut App);
    fn connect_sheet(&self, source: &str, cx: &mut App);
    fn plugin_sources(&self, kind: FolderKind) -> Vec<String>;
    fn plugin_items<'a>(
        &self,
        source: &'a str,
        cx: &'a mut AsyncApp,
    ) -> LocalBoxFuture<'a, Result<Vec<LiveItem>, LiveError>>;
}

pub trait LiveWindow: Sized + 'static {
    fn live_host(&self) -> Host;
    fn window_id(&self) -> &str;
    fn dismiss_hover(&mut self, cx: &mut Context<Self>);
}
