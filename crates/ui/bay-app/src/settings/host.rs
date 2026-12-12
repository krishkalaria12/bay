//! What Settings may reach of the app: the store it shows and edits, the engine it asks, and the browser window's
//! space editor. Everything else of the shell stays out of the panes' reach.

use bay_state::store::Browser;
use gpui::{App, Entity, WindowHandle};
use serde_json::Value;

use crate::app::{Shell, update_store};
use crate::engine::Favicon;
use crate::settings::SettingsWindow;

#[derive(Clone)]
pub struct Host(Entity<Shell>);

impl Host {
    pub fn new(shell: Entity<Shell>) -> Self {
        Self(shell)
    }

    /// The browser's state as Settings shows it.
    pub fn store<'a>(&self, cx: &'a App) -> &'a Browser {
        &self.0.read(cx).store
    }

    /// Changes the browser's state; the app saves it and redraws what shows it.
    pub fn edit(&self, cx: &mut App, change: impl FnOnce(&mut Browser)) {
        update_store(&self.0, cx, change);
    }

    /// One engine call for a profile ("" for the default one); `reply` gets its answer.
    pub fn engine_call(
        &self,
        name: &str,
        profile: &str,
        args: Value,
        cx: &App,
        reply: impl FnOnce(Value) + 'static,
    ) {
        self.0.read(cx).engine.call(name, profile, args, reply);
    }

    /// A site's icon as the engine last drew it, when it has one.
    pub fn favicon(&self, url: &str, cx: &mut App) -> Option<Favicon> {
        self.0
            .update(cx, |shell, _| shell.engine.favicon("", url, None))
    }

    /// Opens the New Space panel (an empty `space`), or a space's look, in the frontmost browser window.
    pub fn edit_space(&self, space: &str, at_look: bool, cx: &mut App) {
        let space = space.to_owned();
        self.0.update(cx, |shell, cx| {
            if let Some(w) = shell.store.resolve_window_id(None) {
                shell.edit_space = Some((w, space, at_look));
                cx.notify();
            }
        });
    }

    /// The Settings window itself, once GPUI has opened it.
    pub fn settings_window(&self, cx: &App) -> Option<WindowHandle<SettingsWindow>> {
        self.0.read(cx).settings_window
    }

    /// The whole shell, for the features Settings hands off to (a page, a sign-in, a dialog) that still take it.
    pub fn shell(&self) -> &Entity<Shell> {
        &self.0
    }
}
