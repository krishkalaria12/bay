//! The app's side of Settings: the browser state, engine, dialogs and services Settings reaches through
//! [`SettingsHost`], and the pages and rows the app's own features add (sync, live folders, plugins, Boosts, automation).

use crate::app::Shell;
use crate::extensions::SETTINGS_WINDOW;
use crate::host::ShellHost;
use crate::prompts::SETTINGS;
use crate::settings::{Host, Place, SettingsHost, SettingsWindow};
use bay_runtime::kill_switches::Active;
use bay_runtime::settings_nav::Page;
use bay_runtime::settings_panes::extensions::Extension;
use bay_runtime::shortcuts::MenuShortcut;
use bay_runtime::updates::{Action, State as UpdateState};
use bay_state::Browser;
use bay_theme::Theme;
use bay_theme::design::Roles;
use gpui::{AnyElement, AnyView, App, Context, Entity, Global, KeyDownEvent, Window, prelude::*};
use live_folders::LivePane;
use plugins::PluginsPane;
use serde_json::{Map, Value};

mod apps;
mod coding_agents;
mod live_folders;
mod mods;
mod plugins;
pub mod sync;

/// The shell the moved panes hand off to (a sign-in, a page, a folder's delete).
struct AppShell(Entity<Shell>);

impl Global for AppShell {}

fn shell(cx: &App) -> Entity<Shell> {
    cx.global::<AppShell>().0.clone()
}

/// The app as Settings holds it.
pub fn host(shell: &Entity<Shell>, cx: &mut App) -> Host {
    if !cx.has_global::<AppShell>() {
        cx.set_global(AppShell(shell.clone()));
    }
    Host::new(ShellHost(shell.clone()))
}

/// Opens Settings at a section or page (and a space's, for Spaces, Passwords and Addresses and cards), or brings it
/// forward.
pub fn open(shell: &Entity<Shell>, pane: Option<&str>, space: Option<&str>, cx: &mut App) {
    let host = host(shell, cx);
    crate::settings::open(&host, pane, space, cx);
}

/// Settings › Live Folders with a service's Connect sheet open (the dev harness's way in).
pub fn open_live_connect(shell: &Entity<Shell>, source: &str, cx: &mut App) {
    let source = source.to_owned();
    let host = host(shell, cx);
    crate::settings::open_then(
        &host,
        Some("liveFolders"),
        None,
        cx,
        move |view, window, cx| live_folders::open_sheet(view, &source, window, cx),
    );
}

impl SettingsHost for ShellHost {
    fn site_shortcuts<'a>(&self, cx: &'a App) -> &'a bay_core::input::discovery::SiteShortcuts {
        &self.0.read(cx).sites
    }

    fn managed_battery_saver(&self, cx: &App) -> Option<bool> {
        self.0.read(cx).engine.battery_saver.managed()
    }

    fn edit_space(&self, space: &str, at_look: bool, cx: &mut App) {
        let space = space.to_owned();
        self.0.update(cx, |shell, cx| {
            if let Some(w) = shell.store.resolve_window_id(None) {
                shell.edit_space = Some((w, space, at_look));
                cx.notify();
            }
        });
    }

    fn delete_space(&self, space: &str, cx: &mut App) {
        crate::prompts::delete_space(&self.0, SETTINGS, space, cx);
    }

    fn dialog(&self, cx: &mut App) -> Option<AnyView> {
        crate::prompts::dialog_overlay(SETTINGS, cx)
    }

    fn observe_settings_frames(
        &self,
        window: &gpui::Window,
        cx: &App,
    ) -> bay_widgets::frames::LayoutTiming {
        crate::diagnostics::observe_frames(window, cx, None)
    }

    fn window_closed(&self, cx: &mut App) {
        crate::prompts::window_gone(SETTINGS, cx);
    }

    fn icon_picker(
        &self,
        current: Option<String>,
        chosen: crate::settings::IconChosen,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        let shell = self.0.clone();
        let grid = cx.new(|cx| {
            crate::icon_grid::IconGrid::new(
                shell,
                None,
                &bay_runtime::space_icons::SPACE_SYMBOLS,
                current,
                (12, 30., 4),
                true,
                window,
                cx,
            )
        });
        cx.subscribe(&grid, move |_, icon: &crate::icon_grid::IconChosen, cx| {
            chosen(icon.0.clone(), cx)
        })
        .detach();
        grid.into()
    }

    fn clear_data(&self, space: &str, done: Box<dyn Fn(&mut App)>, cx: &mut App) -> AnyView {
        let (shell, space) = (self.0.clone(), space.to_owned());
        let dialog = cx.new(|_| {
            crate::pages::clear_data::ClearData::new(crate::pages_host::host(&shell), space, None)
        });
        cx.subscribe(
            &dialog,
            move |_, _: &crate::pages::clear_data::ClearDataDone, cx| done(cx),
        )
        .detach();
        dialog.into()
    }

    fn updates(&self, cx: &App) -> UpdateState {
        crate::updates::state(cx)
    }

    fn update_action(&self, action: Action, cx: &mut App) {
        let parent = bay_platform::services::ServiceParent::capture(cx, Some(SETTINGS));
        crate::updates::action(action, parent, cx);
    }

    fn last_update_check(&self, at: Option<f64>) -> String {
        crate::updates::last_check_text(at)
    }

    fn kill_switches(&self) -> Vec<Active> {
        crate::kill_switches::active()
    }

    fn menu_shortcuts(&self, b: &Browser) -> Vec<MenuShortcut> {
        crate::menu_bar::shortcut_list(b)
    }

    fn pin_key_taken(&self, b: &Browser, combo: &bay_runtime::shortcuts::Combo) -> Option<String> {
        crate::menu_bar::pin_key_taken(b, combo)
    }

    fn pin_shortcut_rejected(&self, b: &Browser, paused: bool) {
        if b.ui
            .focused_window_id
            .as_deref()
            .is_some_and(|w| crate::feature_metrics::counted(b, w))
        {
            let outcome = if paused { "paused" } else { "conflict" };
            crate::telemetry::record(
                "pin_shortcut_result",
                serde_json::json!({"outcome":outcome}),
            );
        }
    }

    fn little_bay_shortcut_taken(&self) -> bool {
        crate::little_bay::shortcut_taken()
    }

    fn syncing(&self) -> Option<bool> {
        let sync = crate::sync::ui();
        (sync.status != bay_sync_engine::SyncStatus::Unavailable).then_some(sync.enabled)
    }

    fn calendar_fixture(&self) -> Option<Vec<Value>> {
        crate::calendar::with(|c| {
            (c.access == crate::calendar::Access::Fixture).then(|| {
                c.calendars
                    .iter()
                    .filter_map(|c| serde_json::to_value(c).ok())
                    .collect()
            })
        })
    }

    fn pane_shown(&self, pane: &str) {
        match pane {
            "plugins" => crate::diagnostics::hit("plugins_opened"),
            "liveFolders" => crate::diagnostics::hit("live_folders_opened"),
            "syncContents" | "syncDevices" => crate::diagnostics::hit("sync_opened"),
            _ => {}
        }
        crate::telemetry::settings(Page::of(pane).section().id);
    }

    fn search_ended(&self, end: bay_settings::SearchEnd) {
        crate::telemetry::settings_search(end);
    }

    fn diagnostic_id(&self) -> Option<String> {
        crate::telemetry::install_id()
    }
    fn reset_diagnostic_id(&self, cx: &mut App) {
        crate::telemetry::reset_id(cx);
    }
    fn export_diagnostics(&self, cx: &mut App) {
        crate::feedback::export(cx);
    }

    fn sharing_error(&self) -> Option<String> {
        crate::telemetry::error()
    }
    fn daily_count(&self) -> bool {
        crate::telemetry::daily_count()
    }
    fn set_daily_count(&self, on: bool, cx: &mut App) {
        crate::telemetry::set_daily_count(on, cx);
    }

    fn extensions(&self, profile: &str, cx: &App) -> Option<Vec<Extension>> {
        crate::extensions::list(cx, profile)
    }

    fn refresh_extensions(&self, profile: &str, changed: bool, cx: &mut App) {
        crate::extensions::refresh(profile, changed, cx);
    }

    fn set_extension_enabled(&self, profile: &str, id: &str, enabled: bool, cx: &mut App) {
        crate::extensions::set_enabled(profile, id, enabled, cx);
    }

    fn add_extension_from_store(&self, link: &str, profile: &str, cx: &mut App) {
        crate::extensions::add_from_web_store(SETTINGS_WINDOW, link, profile, cx);
    }

    fn load_unpacked_extension(&self, profile: &str, path: Option<String>, cx: &mut App) {
        crate::extensions::load_unpacked(SETTINGS_WINDOW, profile, path, cx);
    }

    fn extension_dialog(&self, theme: &Theme, cx: &App) -> Option<AnyElement> {
        crate::extensions::overlays::settings_dialog(theme, cx)
    }

    fn pane(
        &self,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Option<Vec<AnyElement>> {
        match view.nav.pane.as_str() {
            "syncContents" => Some(sync::contents(view, roles, cx)),
            "syncDevices" => Some(sync::devices(roles, cx)),
            "codingAgents" => Some(coding_agents::pane(view, roles, cx)),
            "liveFolders" => Some(live_folders::pane(view, roles, cx)),
            "plugins" => Some(plugins::pane(view, roles, cx)),
            _ => None,
        }
    }

    fn page_value(&self, page: &str, cx: &App) -> Option<String> {
        let count = |count: usize| (count > 0).then(|| count.to_string());
        match page {
            "plugins" => count(plugins::added()),
            "liveFolders" => count(crate::live::read(|live| live.folder_order.len())),
            "codingAgents" => coding_agents::count(cx),
            _ => sync::page_value(page),
        }
    }

    fn sections(
        &self,
        place: Place,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Vec<AnyElement> {
        match place {
            Place::Sync => sync::section(view, roles, cx),
            Place::Boosts => apps::boosts(roles, cx),
            Place::Automation => apps::automation(view, roles, cx),
        }
    }

    fn sheet(
        &self,
        view: &mut SettingsWindow,
        roles: &Roles,
        cx: &mut Context<SettingsWindow>,
    ) -> Option<AnyElement> {
        crate::feedback::sheet(view, roles, cx)
            .or_else(|| sync::sync_sheet(view, roles, cx))
            .or_else(|| mods::preview_sheet(view, roles, cx))
            .or_else(|| plugins::plugin_sheet(view, roles, cx))
            .or_else(|| live_folders::connect_sheet(view, roles, cx))
            .or_else(|| coding_agents::spaces_sheet(view, roles, cx))
    }

    fn sheet_key(
        &self,
        view: &mut SettingsWindow,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<SettingsWindow>,
    ) -> bool {
        (event.keystroke.key == "escape"
            && (crate::feedback::dismiss(view, cx) || dismiss(view, cx)))
            || (event.keystroke.key == "enter" && live_folders::on_return(view, window, cx))
    }

    fn closing(&self, view: &mut SettingsWindow, cx: &mut App) {
        // Closing the window ends a sign-in just as dismissing its sheet does.
        live_folders::end_sheet(view, cx);
        crate::plugins::mods::cancel(cx);
    }

    fn describe(&self, view: &SettingsWindow, out: &mut Map<String, Value>) {
        let live = view
            .slot_ref::<LivePane>()
            .is_some_and(|p| p.sheet.is_some());
        let plugin = view
            .slot_ref::<PluginsPane>()
            .is_some_and(|p| p.sheet.is_some());
        let filter = view.slot_ref::<PluginsPane>().map(|p| p.filter);
        out.insert("mods".into(), (filter == Some(mods::Filter::Mods)).into());
        out.insert("feedback".into(), crate::feedback::describe(view));
        out.insert("liveSheet".into(), live.into());
        out.insert("pluginSheet".into(), plugin.into());
    }
}

/// Closes the sheet one of these panes has open, as its Cancel would.
fn dismiss(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> bool {
    if view.slot::<LivePane>().sheet.is_some() {
        live_folders::end_sheet(view, cx);
    } else if crate::plugins::mods::previewing() {
        crate::plugins::mods::cancel(cx);
    } else if view.slot::<PluginsPane>().sheet.is_some() {
        plugins::close_sheet(view, cx);
    } else if crate::cli::sheet(cx).is_some() {
        crate::cli::set_sheet(None, cx);
    } else {
        return sync::dismiss(view, cx);
    }
    true
}
