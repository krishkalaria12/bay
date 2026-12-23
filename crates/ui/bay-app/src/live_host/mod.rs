//! Live Folders' bridges to app windows, the shared icon grid and plugin callbacks.

pub mod icons;

use std::rc::Rc;

use bay_live::{FolderKind, LiveError, LiveErrorKind, LiveItem};
use bay_live_ui::{Host, LiveHost, LiveWindow, now};
use futures::future::LocalBoxFuture;
use gpui::{App, AsyncApp, Context, Entity};

use crate::app::Shell;
use crate::host::ShellHost;
use crate::window::BrowserWindow;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl LiveWindow for BrowserWindow {
    fn live_host(&self) -> Host {
        self.host.clone()
    }
    fn window_id(&self) -> &str {
        &self.id
    }
    fn dismiss_hover(&mut self, cx: &mut Context<Self>) {
        self.dismiss_hover(cx);
    }
}

impl LiveHost for ShellHost {
    fn downgrade(&self) -> Box<dyn FnOnce() -> Option<Host>> {
        let weak = self.0.downgrade();
        Box::new(move || Some(host(&weak.upgrade()?)))
    }

    fn feed_subscribed(&self) {
        crate::diagnostics::hit("feeds_subscribed");
    }

    fn revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision()
    }

    fn rename(&self, window: String, key: String, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            shell.rename_request = Some((window, key));
            shell.changed(cx);
        });
    }

    fn open_icon_picker(&self, window: &str, folder: &str, cx: &mut App) {
        icons::open(&self.0, window, folder, cx)
    }

    fn choose_icon(&self, window: &str, icon: &str, cx: &mut App) {
        icons::choose(&self.0, window, icon, cx)
    }

    fn connect_sheet(&self, source: &str, cx: &mut App) {
        crate::settings_host::open_live_connect(&self.0, source, cx);
    }

    fn plugin_sources(&self, kind: FolderKind) -> Vec<String> {
        crate::plugins::sources_for(kind)
    }

    fn plugin_items<'a>(
        &self,
        source: &'a str,
        cx: &'a mut AsyncApp,
    ) -> LocalBoxFuture<'a, Result<Vec<LiveItem>, LiveError>> {
        Box::pin(plugin_items(source, cx))
    }
}

/// A plugin's live source's items (pluginSource): its plugin answers, through its sandbox.
async fn plugin_items(source: &str, cx: &mut AsyncApp) -> Result<Vec<LiveItem>, LiveError> {
    let off = || LiveError::new(LiveErrorKind::NotConfigured, "The plugin is off");
    let (plugin, name) = crate::plugins::parse_source_id(source).ok_or_else(off)?;
    if !crate::plugins::enabled(plugin) {
        return Err(off());
    }
    let items = crate::plugins::source_items(plugin, name, cx)
        .await
        .map_err(LiveError::other)?;
    Ok(items
        .into_iter()
        .map(|item| LiveItem {
            id: format!("{source}:{}", item.id),
            source: source.to_owned(),
            url: item.url,
            title: item.title,
            subtitle: item.subtitle.unwrap_or_default(),
            icon: item.icon,
            updated_at: item.updated_at.map_or_else(now, |at| at as i64),
            section: None,
            pr: None,
            doc: None,
        })
        .collect())
}
