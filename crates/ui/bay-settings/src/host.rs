//! The app's side of Settings: the browser state Settings shows and edits, the engine it asks, the app services a few
//! rows drive, and the panes and sections the app's features add. Settings reaches the app through this alone.

use bay_host::HostExt;
use std::rc::Rc;

use bay_runtime::kill_switches::Active;
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_panes::extensions::Extension;
use bay_runtime::shortcuts::MenuShortcut;
use bay_runtime::updates::{Action, State as UpdateState};
use bay_state::Browser;
use bay_theme::Theme;
use bay_theme::design::Roles;
use gpui::{AnyElement, AnyView, App, Context, KeyDownEvent, Window};
use serde_json::{Map, Value};

use super::SettingsWindow;

/// What gets each icon picked in the space icon picker.
pub type IconChosen = Box<dyn Fn(String, &mut App)>;

/// Where in a built-in page the app's features add rows or whole groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Spaces & Sync: sync, its folder and the pages it opens.
    Sync,
    /// Extensions & Apps: the Boosts row, in the group of what adds to Bay.
    Boosts,
    /// Extensions & Apps: the bay command, and the row that opens Coding agents.
    Automation,
}

/// How a search of the settings ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchEnd {
    /// It led to a setting or a pane.
    Opened,
    /// It led to the setting another one needs first.
    NeedsAnother,
    /// It was given up, having found nothing.
    NotFound,
}

/// What the app gives Settings. One per app, shared by every Settings window it opens.
pub trait SettingsHost: bay_host::AppHost {
    fn site_shortcuts<'a>(&self, cx: &'a App) -> &'a bay_core::input::discovery::SiteShortcuts;
    /// The enforced battery saver setting, if managed by policy.
    fn managed_battery_saver(&self, cx: &App) -> Option<bool>;

    // Browser windows, dialogs and pickers.

    /// Opens the New Space panel (an empty `space`), or a space's look, in the frontmost browser window.
    fn edit_space(&self, space: &str, at_look: bool, cx: &mut App);
    /// Asks whether to delete a space, over Settings, and deletes it.
    fn delete_space(&self, space: &str, cx: &mut App);
    /// The app's dialog over Settings, while one is asking.
    fn dialog(&self, cx: &mut App) -> Option<AnyView>;
    fn observe_settings_frames(
        &self,
        window: &Window,
        cx: &App,
    ) -> bay_widgets::frames::LayoutTiming;
    /// The Settings window closed: what asked over it is answered as cancelled.
    fn window_closed(&self, cx: &mut App);
    /// The space icon picker; `chosen` gets each icon picked.
    fn icon_picker(
        &self,
        current: Option<String>,
        chosen: IconChosen,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyView;
    /// Clear Browsing Data for a space; `done` runs when it's dismissed.
    fn clear_data(&self, space: &str, done: Box<dyn Fn(&mut App)>, cx: &mut App) -> AnyView;

    // App services the rows show.

    fn updates(&self, cx: &App) -> UpdateState;
    fn update_action(&self, action: Action, cx: &mut App);
    /// When updates were last looked for, as General says it.
    fn last_update_check(&self, at: Option<f64>) -> String;
    /// The features turned off from afar.
    fn kill_switches(&self) -> Vec<Active>;
    /// The menus' shortcuts, as Shortcuts lists them.
    fn menu_shortcuts(&self, b: &Browser) -> Vec<MenuShortcut>;
    fn pin_key_taken(&self, b: &Browser, combo: &bay_runtime::shortcuts::Combo) -> Option<String>;
    fn pin_shortcut_rejected(&self, b: &Browser, paused: bool);
    /// Another app holds Little Bay's shortcut.
    fn little_bay_shortcut_taken(&self) -> bool;
    /// The calendars the development fixture stands in with, in place of the Mac's.
    fn calendar_fixture(&self) -> Option<Vec<Value>>;
    /// Settings showed a section or a page.
    fn pane_shown(&self, pane: &str);
    /// Whether sync is on (None: this build has none).
    fn syncing(&self) -> Option<bool>;
    /// A search of the settings came to an end.
    fn search_ended(&self, end: SearchEnd);
    fn sharing_error(&self) -> Option<String>;
    /// Whether this copy is counted once a day; a choice apart from sharing.
    fn daily_count(&self) -> bool;
    fn set_daily_count(&self, on: bool, cx: &mut App);
    fn diagnostic_id(&self) -> Option<String>;
    fn reset_diagnostic_id(&self, cx: &mut App);
    fn export_diagnostics(&self, cx: &mut App);

    // Extensions.

    fn extensions(&self, profile: &str, cx: &App) -> Option<Vec<Extension>>;
    /// Reads a profile's extensions again (`changed`: even when they're being read).
    fn refresh_extensions(&self, profile: &str, changed: bool, cx: &mut App);
    fn set_extension_enabled(&self, profile: &str, id: &str, enabled: bool, cx: &mut App);
    /// Opens an extension's store page from a link, to add it there.
    fn add_extension_from_store(&self, link: &str, profile: &str, cx: &mut App);
    /// Loads an unpacked extension from a folder (chosen when `path` is None).
    fn load_unpacked_extension(&self, profile: &str, path: Option<String>, cx: &mut App);
    /// The extension install's dialog over Settings, while one is asking.
    fn extension_dialog(&self, theme: &Theme, cx: &App) -> Option<AnyElement>;

    // What the app's features add.

    /// A pane a feature draws, when the pane shown is one.
    fn pane(
        &self,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Option<Vec<AnyElement>>;
    /// What a feature's page is set to, for the row that opens it: "2", "Off".
    fn page_value(&self, page: &str, cx: &App) -> Option<String>;
    /// What a feature adds to a built-in page: rows for [`Place::Boosts`], headings and groups for the others.
    fn sections(
        &self,
        place: Place,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Vec<AnyElement>;
    /// A feature's sheet over the window, while one shows.
    fn sheet(
        &self,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Option<AnyElement>;
    /// Return or Escape in a feature's sheet: whether it was handled.
    fn sheet_key(
        &self,
        view: &mut SettingsWindow,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<SettingsWindow>,
    ) -> bool;
    /// The window is closing: what the features started in it ends.
    fn closing(&self, view: &mut SettingsWindow, cx: &mut App);
    /// What the features show, for the development harness.
    fn describe(&self, view: &SettingsWindow, out: &mut Map<String, Value>);
}

/// The app as Settings holds it.
#[derive(Clone)]
pub struct Host(Rc<dyn SettingsHost>);

impl Host {
    pub fn new(host: impl SettingsHost + 'static) -> Self {
        Self(Rc::new(host))
    }

    /// Changes the browser's state; the app saves it and redraws what shows it.
    pub fn edit(&self, cx: &mut App, change: impl FnOnce(&mut Browser)) {
        self.0.edit(cx, change);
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
        self.0.call_engine(name, profile, args, cx, Box::new(reply));
    }

    /// Asks over Settings; `done` runs in the window when the person agrees.
    pub fn confirm_in<T: 'static>(
        &self,
        options: ConfirmOptions,
        cx: &mut Context<T>,
        done: impl FnOnce(&mut T, &mut Context<T>) + 'static,
    ) {
        let asker = cx.weak_entity();
        self.0.when_confirmed(
            options.within("settings"),
            cx,
            Box::new(move |cx| {
                let _ = asker.update(cx, done);
            }),
        );
    }
}

impl std::ops::Deref for Host {
    type Target = dyn SettingsHost;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}
